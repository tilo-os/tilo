/**
 * Live-Connected Tilolang View Host (`tilolang-web` WASM ↔ live workspace `peer.actions`).
 *
 * Runs ANY real `.tl` app from `apps/tl/*` directly in the browser via `tilolang-web`
 * WebAssembly, hydrates its store from the live workspace's real Automerge CRDT
 * documents (`ResourceRead` with `answer: "document"`), forwards every pressed typed
 * action straight to `peer.actions.once(...)`, and re-hydrates live whenever the
 * Agent, another person, or another device writes to the workspace.
 */

import {localized, localeMessagesSoon, parseMessages} from '../arrival.mjs';
import {windowPictures} from './window-pictures.mjs';
import {browserSiteAddress, keepsBrowserPage, prepareBrowserPage} from './browser-page.mjs';
import {failedInvocation, invocationFailureKind, lookupFor, trackLookup, isAuthoritativeAccessRefusal, normalizeActionName} from './client.mjs';
import {paintSlider, sliderSnapshot, syncSlider} from './slider.mjs';
import {readingCopies} from './reading-copy.mjs';
import {replyMotion, selectedReply} from './reply-motion.mjs';
import {firstVisibleRow, followPaneFocus, followDraftEnd} from './visible-viewport.mjs';
import {followReplyModels} from './reply-models.mjs';

const failureText = {
  refused: 'That request was refused.',
  confirmation: 'That request required confirmation.',
  signature: 'That request required a device signature.',
  changed: 'The item had changed. Review its latest version.',
  declined: 'Approval for that request was declined.',
  permission: 'That attempt was denied for lack of permission.',
  unavailable: 'The action was unavailable for that attempt.',
  'calculator-display': 'Couldn’t refresh the Calculator display.',
  'calculator-earlier-unsent': 'An earlier calculation wasn’t sent to the workspace.',
  'calculator-earlier-unconfirmed': 'It’s unclear whether an earlier calculation was saved to workspace history.',
  'calculator-unsent': 'This calculation wasn’t sent to the workspace.',
  'calculator-unconfirmed': 'Saving this calculation to workspace history could not be confirmed.',
  failed: 'That attempt failed.',
  'find-refused': 'The page search was refused.',
  'find-failed': 'The page search failed.',
  cancelled: 'That attempt was cancelled.',
  unconfirmed: 'The outcome of that attempt could not be confirmed.',
};

// The viewer and workspace belong to the opened page. Readiness and the
// action provider belong to each press, and may change on reconnect.
export function pressOpening(client) {
  const peer = client?.peer, viewer = peer?.userPublicKey, workspace = client?.workspace;
  const {origin, hostDevice} = peer?.resourceScope ?? {};
  return () => {
    const scope = peer?.resourceScope;
    return !!viewer && !!workspace && client.peer === peer && peer.userPublicKey === viewer &&
      client.workspace === workspace && peer.workspace === workspace &&
      (!origin || origin === scope?.origin) && (!hostDevice || hostDevice === scope?.hostDevice);
  };
}

// The peer returns a fresh scope object on every read. Compare the opening's
// values, including the device, rather than keeping a live reference.
export function pressRecipient(client, opening = () => true) {
  const peer = client?.peer;
  const person = peer?.userPublicKey, workspace = client?.workspace, actions = peer?.actions;
  const {origin, hostDevice} = peer?.resourceScope ?? {};
  const current = () => {
    const scope = peer?.resourceScope;
    return opening() && !!person && !!workspace && !!actions && !!origin && !!hostDevice &&
      client.peer === peer && peer.userPublicKey === person && peer.actions === actions &&
      !actions.retired?.aborted && client.workspace === workspace && peer.workspace === workspace &&
      scope?.workspace === workspace && scope.origin === origin && scope.hostDevice === hostDevice;
  };
  return current() ? current : () => false;
}

// The bridge gives each local press a fresh invocation id. Keep a bounded
// history per opening for copied reports. No id means object identity only.
export function pressReports() {
  const objects = new WeakSet(), recent = new Set();
  return press => {
    const id = press.invocation;
    if (objects.has(press)) return false;
    objects.add(press);
    if (typeof id !== 'string' || !id) return true;
    if (recent.has(id)) return false;
    recent.add(id);
    if (recent.size > 128) recent.delete(recent.values().next().value);
    return true;
  };
}

export function directPressFeedback(press, setting) {
  return !press.call_id && !press._question && !press._composer && !press._entry &&
    !press._startAssistant && !setting && normalizeActionName(press.action) !== 'edit-text';
}

export function pressVisible(host, surface, windowBar) {
  return surface.isConnected && host.style.display !== 'none' && !surface.closest('[hidden],[inert]') &&
    (!windowBar || windowBar.selected());
}

// These Calendar commands only move the view's date. The bridge renders
// the local selection before it forwards the command on the Calendars root.
function calendarNavigation(app, press) {
  return app === 'so.tilo.calendar' && press.resource === 'tl:so.tilo.calendar:root-53uahg6d' &&
    !press.app && !press.provider && !press.call_id && !press.opens && [
      'next_day', 'previous_day', 'next_week', 'previous_week', 'next_month', 'previous_month',
      'show_today', 'go_to_day',
    ].includes(press.action);
}

function calculatorPress(app, press, resource) {
  const arg = press.argument;
  return app === 'so.tilo.calculator' && resource === 'tl:so.tilo.calculator:root-4ny5ora6' &&
      press.resource === resource && press.action === 'calculate' && press.opens === false &&
      !press.app && !press.provider && directPressFeedback(press) &&
      typeof press.invocation === 'string' && press.invocation && typeof arg?.expr === 'string' &&
      typeof arg.in_degrees === 'boolean' && Number.isFinite(arg.answer) && Number.isFinite(arg.memory);
}

export function pressOptions(app, press, resource) {
  const options = resource ? {resource} : {};
  if (calculatorPress(app, press, resource)) {
    return trackLookup(options, press, app);
  }
  return options;
}

export function pressReporter(current, first = pressReports(), app = '', currentDate = () => true, earlier = () => false) {
  const admitted = current();
  return async (press, error, messages, toast, {commandFailure, options, kind = invocationFailureKind(error)} = {}) => {
    if (!admitted || !current() || !first(press)) return;
    const words = await messages().catch(() => null);
    if (!current()) return;
    // Only a known unavailable operation can get the window's more specific
    // explanation. Diagnostic wording cannot establish a lost reply's outcome.
    const detail = kind === 'unavailable' ? commandFailure?.(press, error, words) : null;
    const navigation = kind === 'unavailable' && calendarNavigation(app, press);
    if (navigation && !currentDate()) return;
    const lookup = app === 'so.tilo.calculator' && lookupFor(options, press);
    const prior = lookup && earlier(press);
    const unsent = lookup === 'unsent' && kind === 'unavailable';
    const uncertain = lookup === 'matched' && kind === 'unconfirmed';
    if (unsent) kind = prior ? 'calculator-earlier-unsent' : 'calculator-unsent';
    if (uncertain) kind = prior ? 'calculator-earlier-unconfirmed' : 'calculator-unconfirmed';
    const title = navigation
      ? localized(words, 'press-calendar-navigation', 'The workspace couldn’t apply this date selection.')
      : detail ?? localized(words, `press-${kind}`, failureText[kind]);
    const message = prior && !unsent && !uncertain
      ? localized(words, 'press-calculator-earlier', 'This notice concerns an earlier calculation. { $notice }', {notice:title})
      : title;
    toast({title:message, pressFailure: true});
  };
}

export const EXTRA_EMBED_PACKAGES = Object.freeze([
  'tasks',
  'notes',
  'browser',
  'files',
  'calendar',
]);

const EXTRA_EMBED_APP_IDS = Object.freeze({
  tasks: 'so.tilo.tasks',
  notes: 'so.tilo.notes',
  browser: 'so.tilo.browser',
  files: 'so.tilo.file-explorer',
  calendar: 'so.tilo.calendar',
});

const ACCENT_HEX = Object.freeze({
  red: '#d94c4c',
  orange: '#df7838',
  amber: '#c99a2e',
  olive: '#7d9a32',
  green: '#3e9b5c',
  teal: '#2c9a8d',
  cyan: '#2d95b5',
  sky: '#3d87cc',
  blue: '#5474d6',
  violet: '#8462d4',
  magenta: '#b858b5',
  pink: '#d45488',
});

const SETTINGS_PANE_LABELS = Object.freeze({
  appearance: 'Appearance',
  themes: 'Themes',
  shell: 'Shell',
  accessibility: 'Accessibility',
  notifications: 'Notifications',
  shortcuts: 'Keyboard shortcuts',
  region: 'Region and formats',
  spelling: 'Spelling and text',
  default_apps: 'Default apps',
  workspace: 'People and access',
  content: 'Content limits',
  accounts: 'Accounts',
  billing: 'Billing',
  users: 'Users',
  permissions: 'Permissions',
  apps: 'Apps',
  agent_models: 'Agent models',
  devices: 'Devices and access',
  continuity: 'Continuity',
});

export function resolveSettingsPane(section) {
  const raw = String(section ?? '').trim().toLowerCase()
    .replace(/^settings:\/\//, '').split(/[/?#]/, 1)[0].replace(/-/g, '_');
  if (!raw) return '';
  if (raw === 'models' || raw === 'agent_models') return 'agent_models';
  if (raw === 'external_accounts' || raw === 'accounts') return 'accounts';
  if (raw === 'people' || raw === 'members' || raw === 'workspace') return 'workspace';
  if (raw === 'devices_access' || raw === 'devices_sync' || raw === 'devices') return 'devices';
  if (raw === 'keyboard' || raw === 'pointing') return 'input';
  if (raw === 'keyboard_shortcuts') return 'shortcuts';
  if (raw === 'region_formats') return 'region';
  if (raw === 'time_date') return 'time';
  return raw;
}

export function applyAccentToken(doc, accent) {
  if (!doc?.documentElement?.style) return;
  const clean = typeof accent === 'string' ? accent.trim().toLowerCase() : '';
  const hex = ACCENT_HEX[clean] || (/^#[0-9a-f]{3,8}$/i.test(clean) ? clean : '');
  if (hex) {
    doc.documentElement.style.setProperty('--tilo-accent', hex);
    try { globalThis.localStorage?.setItem('tilo-accent', clean); } catch {}
  } else {
    doc.documentElement.style.removeProperty('--tilo-accent');
    try { globalThis.localStorage?.removeItem('tilo-accent'); } catch {}
  }
}

export function extractReadingRecord(reading) {
  if (!reading || typeof reading !== 'object') return null;
  if (Array.isArray(reading.records)) {
    for (const rec of reading.records) {
      if (!rec || rec.absent) continue;
      const cand = rec.value ?? rec.fields ?? rec.data ?? (rec.document ? null : rec);
      if (cand != null && typeof cand === 'object') return cand;
    }
    return null;
  }
  if (reading.absent) return null;
  return reading.value ?? reading.fields ?? reading.data ?? null;
}

// The session's workspace.activity#feed is a live view. Observe its items
// under one invocation until this window stops displaying that exact page.
export function followHistory(client, mod, handle, paint) {
  const workspace = client.workspace, actions = client.peer?.actions;
  let page, stop, disposed = false;

  function show(key, feed) {
    const result = JSON.parse(mod.web_set_reading(handle, key, JSON.stringify(feed ? {feed} : null)));
    if (result.ok) paint(result.body, {preserveInputValue:true});
  }

  function follow(key) {
    let closed = false, ticket, timer, sequence;
    const deadline = setTimeout(unavailable, 15000);
    function close() {
      if (closed) return;
      closed = true;
      clearTimeout(deadline);
      clearTimeout(timer);
      if (ticket) void ticket.done.then(receipt => {
        if (receipt.state === 'accepted') return ticket.cancel();
      }).catch(() => {});
    }
    function unavailable() {
      if (closed) return;
      close();
      show(key, null);
    }
    function current() {
      if (workspace !== client.workspace || actions !== client.peer?.actions) unavailable();
      return !closed;
    }
    async function observe() {
      try {
        const update = await actions.observe(ticket.id, {waitMs:5000, strict:true});
        if (!current()) return;
        if (update.state === 'item') {
          if (update.sequence !== sequence && Array.isArray(update.value?.entries)) {
            sequence = update.sequence;
            clearTimeout(deadline);
            show(key, update.value);
          } else if (!update.value?.pending && !Array.isArray(update.value?.entries)) {
            return unavailable();
          }
        } else if (update.state !== 'accepted' && update.state !== 'progress') {
          return unavailable();
        }
        // A host can return the same item immediately, even for a waiting read.
        if (!closed) timer = setTimeout(observe, 1000);
      } catch { unavailable(); }
    }
    async function start() {
      const match = /^workspace\.activity\/feed~(this|all)~(all-time|today|week|month)~([^~]*)~(\d+)(?:~(.*))?$/s.exec(key);
      if (!match) return unavailable();
      const [,scope,period,lens,limit,path] = match;
      // A signed browser does not inherit the desktop's seat. Only follow a
      // feed the current workspace actually published to this connection.
      const catalogue = await client.catalogue({refresh:true});
      if (!current()) return;
      const offered = catalogue.providers?.some(p => p.provider === 'tilo.activity');
      const rows = offered ? await client.catalogue({provider:'tilo.activity', refresh:true}) : catalogue;
      const target = (rows.rows ?? rows.actions ?? []).map(row => row.target ?? {
        provider:row.provider, address:row.action?.address ?? row.address,
      }).find(t => t.provider === 'tilo.activity' && t.address?.resource === 'workspace.activity' &&
        t.address.action === 'feed');
      if (!current()) return;
      if (!target) return unavailable();
      ticket = actions.invoke(target, {
        scope:scope === 'this' ? 'this-workspace' : 'all-workspaces',
        period, limit:Number(limit), ...(lens === '-' ? {} : {lens}), ...(path ? {path} : {}),
      });
      const receipt = await ticket.done;
      if (!current()) return;
      if (receipt.state !== 'accepted') return unavailable();
      await observe();
    }
    void start().catch(unavailable);
    return close;
  }

  function dispose() {
    disposed = true;
    stop?.();
    actions?.retired?.removeEventListener('abort', revoke);
  }
  function revoke() {
    dispose();
    if (page) show(page, null);
  }
  actions?.retired?.addEventListener('abort', revoke);
  return {
    refresh() {
      if (disposed) return;
      if (workspace !== client.workspace || actions !== client.peer?.actions) return revoke();
      const next = JSON.parse(mod.web_history_page(handle)).page;
      if (next === page) return;
      stop?.();
      page = next;
      stop = page ? follow(page) : null;
    },
    dispose,
    changed(events) {
      if (events.some(e => e?.app === 'workspace/access' && e.reason === 'refused')) revoke();
    },
  };
}

export function formatFriendlyError(action, raw) {
  let text = String(raw ?? '').trim();
  if (!text) return 'Something went wrong. Please try again.';
  // Unwrap tilolang runtime trap/abort wrappers to expose the authored `require` message.
  text = text
    .replace(/^Error:\s*/i, '')
    .replace(/^the action failed and was rolled back:\s*/i, '')
    .replace(/^trap:\s*/i, '')
    .replace(/^abort:\s*/i, '')
    .replace(/^abort:\s*/i, '')
    .trim();
  if (!text) return 'Something went wrong. Please try again.';
  if (/can't read this workspace's private records/i.test(text)) {
    return 'This device doesn’t have access to your private conversation.';
  }
  if (/RetryLater\(AppSurface\)|waiting for the app surface/i.test(text)) {
    return 'This device is missing the app version used by the workspace.';
  }
  if (/not permitted|may not invoke|permission denied|forbidden|unauthorized|access denied/i.test(text)) {
    return 'You don’t have permission to do that in this workspace.';
  }
  if (/not offered|not available|not supported|is not a function|action .* unavailable|no such action/i.test(text)) {
    return 'This action isn’t available in this session.';
  }
  if (/bad arguments|does not fit a parameter|missing required|invalid argument|expected/i.test(text)) {
    return 'That action could not be completed. Please try again.';
  }
  if (/unreachable|failed to fetch|networkerror|load failed|connection refused/i.test(text)) {
    return 'Couldn’t reach your Tilo host. Check your connection and try again.';
  }
  if (/timed out|timeout/i.test(text)) {
    return 'That took too long to finish. Please try again.';
  }
  if (/not found|no record|no document/i.test(text)) {
    return 'That item could not be found — it may have been removed.';
  }
  if (/panicked at|unreachable|runtimeerror|compileerror|linkerror|wasm|thread '.*' panicked|typeerror|syntaxerror|referenceerror|rangeerror|unexpected token|serde|is no tilolang app|\b(?:http|status)\s+[45]\d\d\b/i.test(text)) {
    return 'Something went wrong while running this action. Please try again.';
  }
  return text.length > 180 ? `${text.slice(0, 177)}…` : text;
}

// The browser's plain textarea accepts Markdown. Apply a toolbar request once
// to the live selection, then use the same input path as a keyboard edit.
function formatDraft(field, command) {
  if (!command || field.disabled || field.readOnly) return;
  const delimiters = new Map([
    ['bold', ['**', '**']], ['italic', ['*', '*']], ['code', ['`', '`']],
    ['fence', ['```\n', '\n```']], ['quote', ['> ', '']],
  ]).get(command.split(':')[0]);
  if (!delimiters) return;
  const [left, right] = delimiters;
  const {selectionStart: start, selectionEnd: end, value} = field;
  const selected = value.slice(start, end);
  const remove = start >= left.length && value.startsWith(left, start - left.length)
      && value.startsWith(right, end);
  if (remove) field.setRangeText(selected, start - left.length, end + right.length);
  else field.setRangeText(left + selected + right, start, end);
  const shift = remove ? -left.length : left.length;
  field.focus({preventScroll: true});
  field.setSelectionRange(start + shift, end + shift);
  queueMicrotask(() => {
    if (field.isConnected) field.dispatchEvent(new Event('input', {bubbles: true}));
  });
}

// Choices share one action key. Keep each value's own button and keyboard
// focus when another group arrives or the selection changes.
function controlKey(node) {
  if (node.dataset.viewGroup) return 'views:' + node.dataset.viewGroup;
  const key = node.tagName + ':' + node.dataset.k;
  // A chip's two sibling buttons fire different events on the same widget.
  if (node.dataset.ev === 'remove' && node.classList.contains('w-chip-rm')) return 'remove:' + key;
  return node.dataset.val !== undefined && node.matches('.w-seg, .w-ac-item, .w-chip, .w-reaction, .w-mini-day')
    ? key + ':' + node.dataset.val : key;
}

// Widget keys are local to a view. Assign document IDs to the live nodes
// after reconciliation so two panes can show the same autocomplete.
let nextCompletion = 0;
const completionIds = new WeakMap();
function completionId(node) {
  if (node.id) return node.id;
  let id = completionIds.get(node);
  while (!id || node.ownerDocument.getElementById(id)) id = 'tilo-ac-' + ++nextCompletion;
  completionIds.set(node, id);
  node.id = id;
  return id;
}

function visibleCompletion(node) {
  return node?.isConnected && !node.closest('[hidden], [inert], [aria-hidden=true]') &&
    (node.checkVisibility?.({visibilityProperty:true}) ?? node.getClientRects().length > 0);
}

function completionList(control) {
  const list = control.querySelector(':scope > .w-ac-list[role=listbox]');
  return visibleCompletion(list) ? list : null;
}

function syncCompletions(root) {
  for (const input of root.querySelectorAll('.w-autocomplete > input[role=combobox]')) {
    const list = completionList(input.parentElement);
    input.setAttribute('aria-expanded', String(!!list));
    input.removeAttribute('aria-activedescendant');
    if (!list) {
      input.removeAttribute('aria-controls');
      continue;
    }
    input.setAttribute('aria-controls', completionId(list));
    for (const option of list.querySelectorAll(':scope > .w-ac-item[role=option]')) {
      const id = completionId(option);
      const selected = option.classList.contains('selected') && visibleCompletion(option);
      option.setAttribute('aria-selected', String(selected));
      if (selected) input.setAttribute('aria-activedescendant', id);
    }
  }
}

// Follow a change of focus, then let the reader pan freely until the
// next change. Scroll just this lane, even inside a zoomed canvas card.
const revealedItems = new WeakMap();
function revealSelection(lane, item, value) {
  const previous = revealedItems.get(lane);
  if (!item) return revealedItems.delete(lane);
  const identity = value ?? item;
  if (previous === identity) return;
  const vertical = value !== undefined;
  const view = lane.getBoundingClientRect();
  const scale = vertical ? view.height / lane.offsetHeight : view.width / lane.offsetWidth;
  if (!scale) return;
  revealedItems.set(lane, identity);
  const rect = item.getBoundingClientRect();
  const delta = vertical
    ? Math.min(0, rect.top - view.top) || Math.max(0, rect.bottom - view.bottom)
    : Math.min(0, rect.left - view.left) || Math.max(0, rect.right - view.right);
  const reduced = lane.ownerDocument.defaultView.matchMedia('(prefers-reduced-motion: reduce)').matches;
  lane.scrollBy({[vertical ? 'top' : 'left']:delta / scale, behavior:previous && !reduced ? 'smooth' : 'instant'});
}

// Enter the group once with Tab. Arrow navigation uses the same buttons
// and typed change actions as a pointer, including individually bound items.
function prepareSegments(root) {
  for (const group of root.querySelectorAll('.w-seg-group:is([role="tablist"],[role="radiogroup"])')) {
    const buttons = [...group.querySelectorAll(':scope > button.w-seg:enabled')];
    const entry = buttons.find(b => b.classList.contains('active')) ?? buttons[0];
    for (const button of buttons) button.tabIndex = button === entry ? 0 : -1;
    if (!group.matches('.w-view-tabs[data-k][data-record]')) continue;
    const head = group.closest('.w-nav-head');
    const shell = head?.closest('.w-nav-shell');
    if (!shell?.dataset.k || shell.dataset.record !== group.dataset.record ||
        shell.matches('.has-sidebar,.has-overview')) continue;
    const content = head.parentElement.querySelector(':scope > .w-nav-content');
    if (!content) continue;
    // Sibling views have different source keys but share one resource
    // switcher. Retain its focus and highlight, never another view's form.
    shell.dataset.viewGroup = group.dataset.k;
    content.dataset.viewBody = shell.dataset.k;
  }
}

// Only read geometry when selection actually changes. The highlight is
// behind the labels and moves independently of their size and hit targets.
function moveSelection(group, previous) {
  if (previous.parentElement !== group || previous.classList.contains('active')) return;
  const current = group.querySelector(':scope > .w-seg.active');
  const win = group.ownerDocument.defaultView;
  if (!current || !win?.KeyframeEffect || !('pseudoElement' in win.KeyframeEffect.prototype) ||
      win.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const width = current.offsetWidth;
  if (!width || !previous.offsetWidth || current.offsetTop !== previous.offsetTop) return;
  let left = previous.offsetLeft, span = previous.offsetWidth;
  const prior = group.selectionMotion;
  if (prior?.target === previous && prior.animation.playState !== 'finished') {
    const progress = prior.animation.effect.getComputedTiming().progress ?? 1;
    left += (prior.left - left) * (1 - progress);
    span += (prior.span - span) * (1 - progress);
    prior.animation.cancel();
  }
  const animation = current.animate([
    {transform:'translateX(' + (left - current.offsetLeft) + 'px) scaleX(' + span / width + ')'},
    {transform:'none'},
  ], {pseudoElement:'::before', duration:180, easing:'cubic-bezier(.2,.75,.25,1)'});
  group.selectionMotion = {animation, target:current, left, span};
  animation.onfinish = animation.oncancel = () => {
    if (group.selectionMotion?.animation === animation) delete group.selectionMotion;
  };
}

// A quick entry's icon and input share an unkeyed hint wrapper. Match that
// sibling by its direct editor when a suggestion row comes or goes. Keep the
// key local to reconciliation: the wrapper itself handles no events.
function childKey(node) {
  if (node.nodeType !== 1) return null;
  if (node.dataset?.k) return controlKey(node);
  // A caption travels with its radio group when adjacent settings
  // appear or disappear. Preserve focus and the moving selection.
  if (node.tagName !== 'DIV') return null;
  if (node.classList.contains('w-seg-field')) {
    const group = node.lastElementChild;
    return group?.dataset.k ? 'field:' + controlKey(group) : null;
  }
  if (!node.classList.contains('w-input-hint')) return null;
  const input = node.firstElementChild;
  if (input?.tagName !== 'INPUT' || input.type !== 'text' || !input.classList.contains('entry')) return null;
  const {k, lvl, workspace, record, field, a, entryCancel} = input.dataset;
  if (!k || a !== 'edit' || entryCancel === undefined) return null;
  return 'entry:' + JSON.stringify([workspace, lvl, k, record, field]);
}

/**
 * Lightweight, zero-dependency DOM morpher for `applyWebBody`.
 * Reuses live DOM nodes (preserving focus, caret, `<select>` popups, scroll, and CSS transitions)
 * instead of tearing down `surface.innerHTML` on every state change.
 */
export function morphChildren(parent, nextParent, activeEl, preserveInputValue) {
  const oldChildren = [...parent.childNodes];
  const nextChildren = [...nextParent.childNodes];
  const keyedOld = new Map();
  for (const child of oldChildren) {
    const key = childKey(child);
    if (key !== null) keyedOld.set(key, child);
  }

  // When a row leaves a keyed list, moving every survivor in front of
  // it detaches live controls and can reload embedded views. Remove just
  // the departing rows first. Mixed lists still match unkeyed nodes by index.
  if (keyedOld.size === oldChildren.length && nextChildren.length < oldChildren.length &&
      nextChildren.every(child => childKey(child) !== null)) {
    const retained = new Set(nextChildren.map(childKey));
    for (const [key,child] of keyedOld) {
      if (!retained.has(key)) child.remove();
    }
  }

  for (let i = 0; i < nextChildren.length; i++) {
    const nextChild = nextChildren[i];
    let match = null;

    const k = childKey(nextChild);
    if (k !== null) {
      match = keyedOld.get(k) || null;
      if (match) keyedOld.delete(k);
    } else {
      const candidate = parent.childNodes[i];
      if (
        candidate
        && candidate.nodeType === nextChild.nodeType
        && (candidate.nodeType !== 1 || (candidate.tagName === nextChild.tagName && childKey(candidate) === null))
      ) {
        match = candidate;
      }
    }

    if (match) {
      const ref = parent.childNodes[i] || null;
      if (match !== ref) {
        // Reparenting a live iframe reloads its document. Drop the old
        // browsing context before moving an ancestor of a Browser page.
        if (match.nodeType === 1 && match.closest('[data-tl-dir="apps/tl/browser"]')) {
          match.querySelectorAll('iframe.w-webview-frame').forEach(frame => frame.remove());
        }
        // Removing a working hint can move a whole composer row. Detaching
        // that row, even briefly, blurs the editor and ends an IME session.
        if (!activeEl || !match.contains(activeEl)) parent.insertBefore(match, ref);
        else if (parent.moveBefore) parent.moveBefore(match, ref);
        else {
          // Older browsers can leave the focused row in place and move
          // the intervening siblings to its other side, in order.
          const after = match.nextSibling;
          const siblings = [...parent.childNodes];
          for (const node of siblings.slice(i, siblings.indexOf(match))) parent.insertBefore(node, after);
        }
      }
      morphNode(match, nextChild, activeEl, preserveInputValue);
    } else {
      const ref = parent.childNodes[i] || null;
      parent.insertBefore(nextChild, ref);
    }
  }

  while (parent.childNodes.length > nextChildren.length) {
    const tail = parent.lastChild;
    if (!tail || badgeExits.get(parent)?.badge === tail) break;
    tail.remove();
  }
}

// Animate only a change of identity following input in this surface. Keep
// one live subtree so editors, media and accessible controls are never doubled.
const lastSwapInput = new WeakMap();
const swaps = new WeakMap();

// Retain only offsets for the lifetime of this resource's view switcher.
// Editors, media and action bindings belong to the outgoing view.
const viewOffsets = new WeakMap();
function replaceViewBody(existing, next) {
  const pane = existing.parentElement;
  const scroller = body => body.querySelector(
    ':scope > .w-scroll > .w-board, :scope > .w-docked > .w-docked-content, :scope > .w-scroll.fill:not(:has(> .w-board))'
  ) ?? body;
  let positions = viewOffsets.get(pane);
  if (!positions) viewOffsets.set(pane, positions = new Map());
  const from = scroller(existing);
  positions.set(existing.dataset.viewBody, [from.scrollLeft, from.scrollTop]);
  existing.replaceWith(next);
  const saved = positions.get(next.dataset.viewBody);
  if (saved) scroller(next).scrollTo({left:saved[0], top:saved[1], behavior:'instant'});
  revealSwap(next, 160);
}

function animateSwap(node, frames, duration) {
  const animation = node.animate(frames, {duration, easing:'cubic-bezier(.2,.75,.25,1)'});
  swaps.set(node, animation);
  animation.onfinish = animation.oncancel = () => {
    if (swaps.get(node) === animation) swaps.delete(node);
  };
  return animation;
}

function revealSwap(node, duration) {
  swaps.get(node)?.cancel();
  swaps.delete(node);
  if (!duration || !node.animate) return;
  let root = node;
  while (root && !lastSwapInput.has(root)) root = root.parentElement;
  const win = node.ownerDocument.defaultView;
  if (!root || win.performance.now() - lastSwapInput.get(root) > 300 ||
      win.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const fade = animateSwap(node, [{opacity:0.48}, {opacity:1}], duration);
  // Only measure a dialog on a step change, never while typing or polling.
  // Use local CSS pixels even inside a scaled pane. A quick reversal starts
  // from the height currently on screen, before cancelling the first move.
  const body = node.closest('.w-modal-body');
  const sheet = body?.closest('.w-modal');
  if (!sheet) return;
  const from = sheet.offsetHeight;
  swaps.get(sheet)?.cancel();
  swaps.get(body)?.cancel();
  // Reconciliation installs the new controls and restores focus first.
  // Resize the sheet itself so its contents never stretch or scale.
  queueMicrotask(() => {
    if (swaps.get(node) !== fade || !node.isConnected || !sheet.contains(node)) return;
    const to = sheet.offsetHeight;
    if (from && to && Math.abs(to - from) >= 2) {
      // A temporary scrollbar would squeeze the row labels for just a
      // few frames. Keep real overflow scrollable throughout the move.
      if (to > from && body.scrollHeight <= body.clientHeight) {
        animateSwap(body, [{scrollbarWidth:'none'}, {scrollbarWidth:'none'}], duration * 2);
      }
      animateSwap(sheet, [{height:from+'px'}, {height:to+'px'}], duration * 2);
    }
  });
}

function fadeDuration(node) {
  const fade = node.ownerDocument.defaultView.getComputedStyle(node).getPropertyValue('--tilo-fade').trim() || '130ms';
  return parseFloat(fade) * (fade.endsWith('ms') ? 1 : 1000);
}

// Keep the outgoing corner on the moving tile, outside the accessible
// name and the hit target. A new delivery takes it back immediately.
const badgeExits = new WeakMap();
function clearCorner(button, badge) {
  const doc = button.ownerDocument;
  if (!badge.animate || doc.hidden) return;
  const reduced = doc.defaultView.matchMedia('(prefers-reduced-motion: reduce)');
  if (reduced.matches) return;
  const duration = fadeDuration(button);
  if (!(duration > 0)) return;
  badge.setAttribute('aria-hidden', 'true');
  badge.style.pointerEvents = 'none';
  button.append(badge);
  const motion = badge.animate([{opacity:1, scale:'1'}, {opacity:0, scale:'.72'}],
    {duration, easing:'ease-out', fill:'forwards'});
  function remove() {
    reduced.removeEventListener('change', remove);
    badgeExits.delete(button);
    badge.remove();
    motion.onfinish = motion.oncancel = null;
    motion.cancel();
  }
  badgeExits.set(button, {badge, remove});
  reduced.addEventListener('change', remove);
  motion.onfinish = motion.oncancel = remove;
}

// A new count belongs to the corner of the live button. Keep a burst
// to one pulse and leave launch travel and the magnifier's transform alone.
const badgePulses = new WeakMap();
function updateBadge(button, before, after, escalated = false) {
  const previous = badgePulses.get(button);
  const arrived = after && (!before || escalated || after === 'alert' || Number(after) > (Number(before) || 0));
  if (!arrived) {
    previous?.cancel();
    return;
  }
  const doc = button.ownerDocument;
  if (doc.hidden || previous?.playState === 'running' || previous?.playState === 'paused') return;
  const badge = button.querySelector(':scope > .w-badge, :scope > .w-dot, :scope.w-reaction > span');
  if (!badge?.animate) return;
  const reduced = doc.defaultView.matchMedia('(prefers-reduced-motion: reduce)');
  if (reduced.matches) return;
  const pulse = badge.animate([
    {scale:'1', easing:'cubic-bezier(.2,.7,.3,1)'},
    {scale:'1.06', offset:.3, easing:'ease-in-out'},
    {scale:'1'},
  ], {duration:300, composite:'add'});
  badgePulses.set(button, pulse);
  const cancel = () => pulse.cancel();
  reduced.addEventListener('change', cancel);
  pulse.onfinish = pulse.oncancel = () => {
    reduced.removeEventListener('change', cancel);
    if (badgePulses.get(button) === pulse) badgePulses.delete(button);
  };
}

// A bottom sheet can cover the message it acts on. Quote only the opening
// line of its reading, never nested results, tool activity or controls.
function identifyMessage(tools) {
  if (tools.closest('[data-dialogue]')) tools.setAttribute('aria-orientation', 'vertical');
  const row = tools.parentElement;
  const stamp = row?.querySelector(':scope > .w-msg-head > time, :scope > time.grouped-time');
  const when = stamp?.title || stamp?.textContent;
  if (when) tools.dataset.stamp = when;
  else delete tools.dataset.stamp;
  const reading = row?.querySelector(':scope > .w-reading');
  const first = reading?.firstElementChild;
  const source = first?.matches('.w-code-block') ? first.querySelector('code') : first ?? reading;
  const line = source?.textContent.trim().split('\n', 1)[0] ?? '';
  if (!line) delete tools.dataset.excerpt;
  else tools.dataset.excerpt = line.length > 160 ? line.slice(0, 159).replace(/[\uD800-\uDBFF]$/, '') + '…' : line;
}

// An unbound entry can reuse the same control key under a different
// parent. Leave refused words available to copy only in the original DOM.
const refusedEntries = new WeakSet();

export function sendBoundEdit(el, sendWebCmd, note, origin) {
  if (refusedEntries.has(el)) return;
  const mode = el.dataset.bind || el.dataset.a;
  const reply = sendWebCmd({
    kind: 'edit',
    level: el.dataset.lvl || 'root',
    key: el.dataset.k,
    text: el.value,
    mode,
    note: note ? origin : undefined,
  }, {debounceForward: true, note, editor:el});
  if (reply?.ok === false && mode === 'edit' && el.tagName === 'INPUT'
      && el.classList?.contains('entry') && !el.dataset.field && !el.dataset.submit) {
    refusedEntries.add(el);
  }
}

// Disclosure belongs to a single focused DOM control, never to app state.
const visibleSecrets = new WeakMap();
const textDrafts = new WeakMap();

function morphNode(existing, next, activeEl, preserveInputValue) {
  if (existing.nodeType === 3 || existing.nodeType === 8) {
    // Setting nodeValue resets both selection endpoints in a live answer.
    // Appending only the new words leaves even a backward selection intact.
    if (existing.data === next.data) return;
    if (next.data.startsWith(existing.data)) existing.appendData(next.data.slice(existing.length));
    else existing.data = next.data;
    return;
  }
  if (existing.nodeType !== 1 || next.nodeType !== 1) return;
  // The decoder owns the ready flag. A fresh element for a changed
  // portrait prevents the previous person's image persisting during decode.
  if (existing.tagName === 'IMG' && existing.classList.contains('w-portrait') &&
      next.classList.contains('w-portrait')) {
    if (existing.dataset.portrait !== next.dataset.portrait ||
        (!next.hasAttribute('data-portrait') && existing.getAttribute('src') !== next.getAttribute('src'))) {
      existing.replaceWith(next);
    }
    return;
  }
  if (keepsBrowserPage(existing, next)) return;
  if (existing.dataset.viewBody && next.dataset.viewBody &&
      existing.dataset.viewBody !== next.dataset.viewBody) {
    replaceViewBody(existing, next);
    return;
  }
  // A reused control key can now edit a different record. Keep the caret and
  // local text only while the control still edits the same field.
  if (existing.tagName !== next.tagName || refusedEntries.has(existing)
      || existing.dataset?.record !== next.dataset?.record
      || existing.dataset?.field !== next.dataset?.field) {
    existing.replaceWith(next);
    return;
  }

  // A status update often changes one card out of an entire roster.
  // Let the browser compare the other subtrees without walking every icon
  // and attribute in JS. Live form values can differ from their markup.
  if (existing.matches('.w-card,.w-board-card,.w-nav-sidebar,.w-nav-item-wrap') &&
      existing.isEqualNode(next) && !existing.querySelector(
        'textarea,select,[contenteditable],input:not(.w-row-check[type=checkbox]),' +
        'input:indeterminate,input:checked:not([checked]),input[checked]:not(:checked)')) return;

  if (next.hasAttribute('data-swap') && existing.hasAttribute('data-swap') &&
      existing.dataset.swap !== next.dataset.swap) {
    // A different preview starts at its beginning. Preserve the scroll
    // position for updates to the same file and for embedded windows.
    const preview = existing.firstElementChild;
    if (preview?.classList.contains('w-scroll')) preview.scrollTop = preview.scrollLeft = 0;
    revealSwap(existing, Number(next.dataset.swapMs));
  }
  if (next.heldEditor === existing) return;
  // Streaming a reply leaves the reader's prompt selection and scroll intact.
  if (next.classList.contains('w-prompts') && existing.classList.contains('w-prompts')) return;
  // Keep brief feedback while unrelated parts of an answer stream in.
  if (existing.hasAttribute('data-copied') && next.matches('[data-copy-code],[data-copy-text]') &&
      existing.dataset.copyDone === next.dataset.copyDone &&
      existing.dataset.copyText === next.dataset.copyText &&
      existing.closest('.w-code-block')?.querySelector('code')?.textContent ===
        next.closest('.w-code-block')?.querySelector('code')?.textContent) return;

  const isFocusedInput = activeEl === existing && (
    existing.tagName === 'INPUT' || existing.tagName === 'TEXTAREA' || existing.tagName === 'SELECT'
  );
  const escalated = existing.tagName === 'BUTTON' && next.hasAttribute('data-attention') &&
    !existing.hasAttribute('data-attention');
  const changedBadge = existing.tagName === 'BUTTON' && existing.dataset.icon === next.dataset.icon &&
    (escalated || existing.dataset.unread !== next.dataset.unread);
  const reactionCount = existing.tagName === 'BUTTON' && existing.classList.contains('w-reaction')
    && existing.lastElementChild?.textContent;
  const priorCount = changedBadge && existing.dataset.unread;
  if (existing.tagName === 'BUTTON' && (next.dataset.unread || existing.dataset.icon !== next.dataset.icon)) {
    badgeExits.get(existing)?.remove();
  }
  const corner = priorCount && !next.dataset.unread && existing.closest('.w-magnify') &&
    existing.querySelector(':scope > .w-badge, :scope > .w-dot');
  const previousFormat = existing.dataset?.richFormat;
  // A keystroke or incoming reply redraws the toolbar. Carry the live
  // upload indicator only across patches of the very same control.
  if (existing.dataset.uploading && existing.dataset.k === next.dataset.k &&
      existing.dataset.record === next.dataset.record && existing.dataset.icon === next.dataset.icon) {
    for (const attr of ['data-uploading','aria-busy','aria-label','title']) {
      next.setAttribute(attr, existing.getAttribute(attr));
    }
    next.style.setProperty('--uploaded', existing.style.getPropertyValue('--uploaded'));
  }
  if (existing.tagName === 'DETAILS' && existing.open && existing.dataset.k === next.dataset.k &&
      existing.dataset.record === next.dataset.record) {
    const inset = existing.style.getPropertyValue('--step-inset');
    if (inset) next.style.setProperty('--step-inset', inset);
  }
  // A streamed token can arrive while a pinned activity is folding.
  // Keep its visible slice until the reader opens this disclosure again.
  if (existing.tagName === 'DETAILS' && !existing.open && !next.open &&
      existing.dataset.k === next.dataset.k && existing.dataset.record === next.dataset.record) {
    const skip = existing.style.getPropertyValue('--activity-skip');
    if (skip) next.style.setProperty('--activity-skip', skip);
  }
  if (existing.tagName === 'TEXTAREA' && next.hasAttribute('data-field-cancel') &&
      existing.dataset.k === next.dataset.k && existing.dataset.record === next.dataset.record) {
    const room = existing.style.getPropertyValue('--revision-room');
    if (room) next.style.setProperty('--revision-room', room);
  }
  const nextNames = new Set(next.getAttributeNames());
  // The reader owns a native disclosure across streaming patches. When
  // the app supplies or releases control, apply its new state instead.
  const keepOpen = existing.tagName === 'DETAILS' && (
    existing.classList.contains('w-overflow-menu') ||
    (existing.matches('.w-menu-group') && next.matches('.w-menu-group') &&
      existing.firstElementChild?.textContent === next.firstElementChild?.textContent) ||
    (existing.matches('.w-disclosure:not([data-expanded])') && !next.hasAttribute('data-expanded'))
  );
  for (const attr of existing.getAttributeNames()) {
    if (attr === 'open' && keepOpen) continue;
    if (attr === 'data-autofocused' && nextNames.has('autofocus') &&
        existing.dataset.k === next.dataset.k && existing.dataset.record === next.dataset.record) continue;
    if (attr === 'aria-busy' && existing.matches('textarea.w-rich-input[data-submit]') &&
        existing.dataset.record === next.dataset.record && existing.dataset.k === next.dataset.k) continue;
    // The dialogue pass below updates this after patching the prose. Avoid
    // invalidating every short byline twice as the latest answer streams.
    if (attr === 'data-brief' && next.matches('.w-hover-toolbar, .w-row:has(> button[data-icon="reply"])')) continue;
    if (attr === 'data-copied' && next.dataset.icon === 'copy' && existing.dataset.k === next.dataset.k) continue;
    if (attr === 'disabled' && existing.classList.contains('w-tool-page')) continue;
    if (attr === 'data-pin-first' && next.classList.contains('w-table-wrap')) continue;
    if ((attr === 'data-paged' || attr === 'data-slots') && existing.classList.contains('document-tools')) continue;
    if ((attr === 'data-show' || attr === 'data-step-visible') && existing.classList.contains('w-history-jump')) continue;
    if (attr === 'popover' && (existing.matches('.w-msg > .w-hover-toolbar') ||
        (next.matches('.w-ctx-popup[data-menu-for]') && next.dataset.menuFor === existing.dataset.menuFor))) continue;
    // The generated transcript wrapper owns its scrollbar measurement.
    if (attr === 'style' && existing.classList.contains('w-conversation') && next.classList.contains('w-conversation')) continue;
    if (attr === 'data-sidebar-collapsed' || attr === 'data-drawer-open' || attr === 'data-restoring') continue;
    if (attr === 'contenteditable' && existing.dataset?.a === 'edit') continue;
    if (!nextNames.has(attr)) existing.removeAttribute(attr);
  }
  if (existing.tagName === 'INPUT' && visibleSecrets.has(existing) &&
      (next.type !== 'password' || next.disabled || next.dataset.k !== existing.dataset.k ||
       (next.value !== existing.value && next.value !== (existing._tiloAppVal ?? existing.defaultValue)))) {
    visibleSecrets.get(existing)();
  }
  for (const attr of nextNames) {
    if (attr === 'type' && visibleSecrets.has(existing)) continue;
    if (attr === 'aria-expanded' && existing.classList.contains('w-prompt-toggle')) continue;
    // Line wrapping belongs to the reader while the code streams in.
    if (attr === 'aria-pressed' && existing.matches('.w-code-wrap') && next.matches('.w-code-wrap')) continue;
    // These groups start expanded. A live update must respect a fold, too.
    if (attr === 'open' && existing.matches('.w-nav-disclosure, .w-list-group')) continue;
    if (attr === 'value' && (existing.tagName === 'INPUT' || existing.tagName === 'TEXTAREA')) {
      const nextVal = next.getAttribute(attr) ?? '';
      const prevAppVal = existing._tiloAppVal !== undefined
        ? existing._tiloAppVal
        : (existing.getAttribute('value') ?? '');
      existing._tiloAppVal = nextVal;
      const clearedByApp = nextVal === '' && prevAppVal !== '' && !preserveInputValue && !existing.dataset.inputEvent;
      const boundRange = existing.type === 'range' && existing.dataset.a === 'edit';
      if (!textDrafts.has(existing) && (((!isFocusedInput || boundRange) && (!preserveInputValue || existing.value === '')) || clearedByApp)) {
        if (existing.value !== nextVal) {
          visibleSecrets.get(existing)?.();
          existing.value = nextVal;
        }
      }
      continue;
    }
    if (attr === 'checked' && existing.tagName === 'INPUT') {
      existing.checked = true;
      continue;
    }
    const val = next.getAttribute(attr);
    if (existing.getAttribute(attr) !== val) existing.setAttribute(attr, val);
  }
  if (existing.tagName === 'INPUT') {
    syncSlider(existing);
    if (existing.indeterminate && !nextNames.has('aria-checked') && existing.matches('.w-checkbox > input')) {
      existing.indeterminate = false;
    }
  }
  if (existing.tagName === 'INPUT' && existing.type === 'checkbox' && !nextNames.has('checked')) {
    existing.checked = false;
  }
  if (existing.tagName === 'TEXTAREA') {
    const nextVal = next.textContent ?? '';
    const prevAppVal = existing._tiloAppVal !== undefined
      ? existing._tiloAppVal
      : (existing.textContent ?? '');
    existing._tiloAppVal = nextVal;
    const clearedByApp = nextVal === '' && prevAppVal !== '' && !preserveInputValue;
    const update = (!isFocusedInput && (!preserveInputValue || existing.value === '')) || clearedByApp;
    // Assigning stale text and restoring it destroys native Undo and selection.
    if (update && !textDrafts.has(existing) && existing.value !== nextVal) existing.value = nextVal;
    if (previousFormat !== existing.dataset?.richFormat) formatDraft(existing, existing.dataset?.richFormat);
    return;
  }
  if (existing.tagName === 'SELECT') {
    morphChildren(existing, next, activeEl, preserveInputValue);
    const selOpt = next.querySelector('option[selected]');
    if (!isFocusedInput && selOpt && existing.value !== selOpt.value) {
      existing.value = selOpt.value;
    }
    return;
  }
  if (existing.namespaceURI === 'http://www.w3.org/2000/svg') {
    // A reading keeps the same shapes between values. Update their attributes
    // in place so a transition can reverse from its current frame. A different
    // figure lands immediately, as do icons and directly manipulated charts.
    if (existing.isEqualNode(next)) return;
    if (existing.matches('.w-drawing[data-reading] > .w-drawing-svg, .w-ring > svg') &&
        existing.childElementCount === next.childElementCount &&
        Array.from(existing.children).every((shape, i) =>
          shape.localName === next.children[i].localName && shape.dataset.idx === next.children[i].dataset.idx)) {
      morphChildren(existing, next, activeEl, preserveInputValue);
    } else {
      existing.innerHTML = next.innerHTML;
    }
    return;
  }
  if (existing.classList.contains('w-scroll') && next.firstElementChild?.classList.contains('w-col') &&
      next.querySelector(groupedCard)) {
    updateCardGroups(existing, next, activeEl, preserveInputValue);
    return;
  }
  if (existing.hasAttribute('data-opens-item')) {
    updateOverview(existing, next, activeEl, preserveInputValue);
    return;
  }
  if (existing.hasAttribute('popover') && existing.matches('.w-msg > .w-hover-toolbar')) identifyMessage(existing);
  const selected = existing.classList.contains('w-seg-group') && existing.querySelector(':scope > .w-seg.active');
  morphChildren(existing, next, activeEl, preserveInputValue);
  if (selected) moveSelection(existing, selected);
  if (reactionCount && reactionCount !== existing.lastElementChild?.textContent) {
    updateBadge(existing, reactionCount, existing.lastElementChild?.textContent);
  }
  if (changedBadge) updateBadge(existing, priorCount, existing.dataset.unread, escalated);
  if (corner && !corner.parentNode) clearCorner(existing, corner);
}

// Use the same signed workspace action as desktop. A display name does not bind a recipient.
export async function issueWorkspaceInvitation(client, argument = {}) {
  return (await requestInvitation(client, argument)).link;
}

export async function inviteWaitingPerson(client, requestId) {
  if (typeof requestId !== 'string' || !/^[a-f0-9]{64}$/i.test(requestId)) {
    throw new Error('Open the wait list again to check this request.');
  }
  const issued = await requestInvitation(client, {role: 'editor'}, requestId);
  return issued.sent === true ? {sent: true} : {sent: false, link: issued.short_link || issued.link};
}

async function requestInvitation(client, argument, requestId) {
  const workspace = String(argument?.workspace || client.workspace || '').trim();
  if (!workspace || workspace !== client.workspace) {
    throw new Error('Open the workspace you want to invite someone to.');
  }
  const role = String(argument?.role || 'editor').trim().toLowerCase();
  const name = String(argument?.invitee_name ?? '').trim();
  const inviter = client.peer?.displayName?.trim() || client.peer?.member?.label?.trim();
  const issued = unwrapActionOutput(await client.invoke('tilo.workspace', 'invite', {
    role,
    ...(name ? {invitee_name: name} : {}),
    ...(requestId ? {wait_list_entry: requestId} : {}),
    ...(inviter ? {inviter_name: inviter} : {}),
  }));
  if (issued.workspace !== workspace || typeof issued.link !== 'string' || !issued.link.trim()) {
    throw new Error('The workspace did not return an invitation link. Check pending invitations.');
  }
  return issued;
}

function unwrapActionOutput(out) {
  if (!out || typeof out !== 'object') return {};
  return out.output ?? out.value ?? out.result ?? out;
}

function toPublishedResourceAddress(appId, id) {
  const s = String(id ?? '').trim();
  if (!s) return '';
  if (/^tl:[^:]+:.+$/.test(s)) return s;
  const app = String(appId ?? '').trim();
  return app ? `tl:${app}:${s}` : '';
}

// A first write can also initialize the root. Only the action's singular
// return value identifies the item to open among those writes. Neither list
// has a meaningful order, and both must attest the same published address.
function createdReceiver(app, resources, value) {
  if (!Array.isArray(resources) || !resources.length
      || !resources.every(r => typeof r === 'string' && r.startsWith(`tl:${app}:`) && r.length > app.length + 4)) return null;
  if (!value?.id) return resources.length === 1 ? resources[0] : null;
  if (value.app !== app || typeof value.id !== 'string' || !value.kind?.startsWith?.(`tl.${app}.`)
      || !Array.isArray(value.made)) return null;
  const address = toPublishedResourceAddress(app, value.id);
  const matches = value.made.filter(item => item?.id === value.id || item?.address === address);
  return matches.length === 1 && matches[0].id === value.id && matches[0].address === address
    && resources.filter(r => r === address).length === 1 ? address : null;
}

function remapResourceRef(val, provisionalMap) {
  if (typeof val === 'string') {
    // Only remap exact app-qualified `tl:<app>:<id>` resource references; never
    // rewrite bare strings or references belonging to other apps.
    return provisionalMap.has(val) ? provisionalMap.get(val) : val;
  }
  if (Array.isArray(val)) {
    let changed = false;
    const next = val.map(item => {
      const mapped = remapResourceRef(item, provisionalMap);
      if (mapped !== item) changed = true;
      return mapped;
    });
    return changed ? next : val;
  }
  return val;
}

function remapProvisionalArgs(arg, resourceParams, provisionalMap) {
  if (
    !provisionalMap
    || provisionalMap.size === 0
    || !arg
    || typeof arg !== 'object'
    || Array.isArray(arg)
    || !Array.isArray(resourceParams)
    || resourceParams.length === 0
  ) {
    return arg;
  }
  let changed = false;
  const next = {...arg};
  for (const name of resourceParams) {
    if (!Object.prototype.hasOwnProperty.call(arg, name)) continue;
    const mapped = remapResourceRef(arg[name], provisionalMap);
    if (mapped !== arg[name]) {
      next[name] = mapped;
      changed = true;
    }
  }
  return changed ? next : arg;
}

function resourceRefMatchesFailed(val, failedProvisionals) {
  if (typeof val === 'string') return failedProvisionals.has(val);
  if (Array.isArray(val)) return val.some(item => resourceRefMatchesFailed(item, failedProvisionals));
  return false;
}

function referencesFailedProvisionalArgs(arg, resourceParams, failedProvisionals) {
  if (
    !failedProvisionals
    || failedProvisionals.size === 0
    || !arg
    || typeof arg !== 'object'
    || Array.isArray(arg)
    || !Array.isArray(resourceParams)
    || resourceParams.length === 0
  ) {
    return false;
  }
  for (const name of resourceParams) {
    if (!Object.prototype.hasOwnProperty.call(arg, name)) continue;
    if (resourceRefMatchesFailed(arg[name], failedProvisionals)) return true;
  }
  return false;
}

// The package declaration names the app. Other strings (including keywords
// and document titles) are not alternate names for it.
export function appTitles(appId, catalogues) {
  const key = 'd-' + appId.replace(/[^a-zA-Z0-9_-]/g, '-');
  const titles = {};
  for (const [file, text] of catalogues) {
    if (!file.endsWith('.ftl')) continue;
    const title = parseMessages(text).get(key);
    if (title && !title.includes('{')) titles[file.slice(0, -4)] = title;
  }
  return titles;
}

// Fetch the built-in packages while the browser instantiates the engine.
// Older deployments have only apps.json, or an index of source packages.
async function startupCatalogue(base, mod) {
  if (typeof mod.merge_files !== 'function') return null;
  const index = await fetch(`${base}/apps-index.json`);
  if (index.status === 404) return null;
  if (!index.ok) throw new Error(`apps-index.json: HTTP ${index.status}`);
  const apps = await index.json();
  if (typeof mod.merge_startup_packages !== 'function' || !apps.some(app => app.startup)) {
    return {apps};
  }
  const res = await fetch(`${base}/startup.json`);
  if (!res.ok) throw new Error(`startup.json: HTTP ${res.status}`);
  return {apps, bundle: await res.text()};
}

const webBase = new URL('../tilolang-web/', import.meta.url).href;
// A stylesheet mounted inline otherwise resolves its fonts against the
// document root, even in a tab still running a previous release.
function appStyles(css) {
  return css.replaceAll('url("/tilolang-web/fonts/', `url("${webBase}fonts/`);
}

let enginePromise = null;

// Stay with this shell's engine across deployments, including lazy app loads
// from a tab that was open before the new version arrived.
export function loadTilolangEngine(baseUrl = webBase) {
  if (enginePromise) return enginePromise;
  enginePromise = (async () => {
    const cleanBase = baseUrl.replace(/\/$/, '');
    const mod = await import(`${cleanBase}/tilolang_web.js`);
    const [, catalogue] = await Promise.all([
      mod.default({module_or_path: `${cleanBase}/tilolang_web_bg.wasm`}),
      startupCatalogue(cleanBase, mod),
    ]);

    const loadedApps = new Set();
    const loadingApps = new Map();
    let filesJson = '';
    const apps = catalogue?.apps ?? [];
    const lazyMode = catalogue !== null;
    let filesCached = lazyMode;
    if (catalogue?.bundle !== undefined) {
      const merged = JSON.parse(mod.merge_startup_packages(catalogue.bundle));
      if (!merged.ok) throw new Error(merged.message);
      for (const dir of merged.roots) loadedApps.add(dir.replace(/^apps\/tl\//, ''));
    }

    if (!lazyMode) {
      const appsRes = await fetch(`${cleanBase}/apps.json`);
      if (!appsRes.ok) throw new Error(`apps.json: HTTP ${appsRes.status}`);
      filesJson = await appsRes.text();
      if (typeof mod.set_files === 'function') {
        const cached = JSON.parse(mod.set_files(filesJson));
        filesCached = Boolean(cached?.ok);
      }
      const filesObj = JSON.parse(filesJson);
      const locales = new Map();
      for (const [file, text] of Object.entries(filesObj)) {
        const match = /^(apps\/tl\/[^/]+)\/locales\/([^/]+\.ftl)$/.exec(file);
        if (!match) continue;
        if (!locales.has(match[1])) locales.set(match[1], []);
        locales.get(match[1]).push([match[2], text]);
      }
      for (const key of Object.keys(filesObj).sort()) {
        if (!key.startsWith('apps/tl/') || !key.endsWith('/app.tl')) continue;
        const dir = key.slice(0, -'/app.tl'.length);
        const src = filesObj[key] || '';
        const m = src.match(/^app\s+([\w.-]+)\s+"([^"]+)"/m);
        const appId = m ? m[1] : `so.tilo.${dir.slice('apps/tl/'.length)}`;
        apps.push({
          dir,
          slug: dir.slice('apps/tl/'.length),
          appId,
          titles: appTitles(appId, locales.get(dir) ?? []),
          title: m ? m[2] : dir.slice('apps/tl/'.length),
        });
      }
    }

    async function ensureAppFiles(appDir) {
      if (!lazyMode) return;
      const slug = appDir.replace(/^apps\/tl\//, '').replace(/\/.*$/, '');
      if (loadedApps.has(slug)) return;
      if (loadingApps.has(slug)) return loadingApps.get(slug);
      const p = (async () => {
        const res = await fetch(`${cleanBase}/apps/${encodeURIComponent(slug)}.json`);
        if (!res.ok) throw new Error(`app bundle ${slug}: HTTP ${res.status}`);
        const text = await res.text();
        const merged = JSON.parse(mod.merge_files(text));
        if (!merged?.ok) throw new Error(merged?.message || `merge_files ${slug} failed`);
        loadedApps.add(slug);
      })().finally(() => {
        loadingApps.delete(slug);
      });
      loadingApps.set(slug, p);
      return p;
    }

    return {mod, filesJson, filesCached, apps, ensureAppFiles};
  })().catch(err => {
    enginePromise = null;
    throw err;
  });
  return enginePromise;
}

const SERVICE_ALIASES = Object.freeze({
  models: 'tilo.models',
  accounts: 'tilo.accounts',
  workspace: 'tilo.workspace',
});

export function parseTargetApp(pressed, fallbackAppId) {
  if (pressed?.app) {
    const app = String(pressed.app).trim();
    const head = app.split('/')[0];
    return SERVICE_ALIASES[head] ?? head;
  }
  const res = String(pressed?.resource ?? '').trim();
  const tlMatch = res.match(/^tl:([^:]+):/);
  if (tlMatch) return tlMatch[1];
  if (res === 'so.tilo.session' || res.startsWith('so.tilo.session/')) return 'so.tilo.session';
  const dotted = res.match(/^((?:so\.)?tilo\.[^/:]+)(?:\/|$)/);
  if (dotted) return dotted[1];
  const head = res.split('/')[0];
  if (head in SERVICE_ALIASES) return SERVICE_ALIASES[head];
  return fallbackAppId;
}

const SESSION_OPEN_ACTIONS = new Set([
  'open_app',
  'open-app',
  'open_settings',
  'open-settings',
  'open',
]);

// Keep a reader's hour through app updates and zoom changes. A new
// period opens just before its first meeting, with midnight still reachable.
const hourGrids = new WeakMap();
function refreshHours(grid, nowMs) {
  const {period, offset, nowZone} = grid.dataset;
  const hour = parseFloat(grid.style.getPropertyValue('--hour-h'));
  let state = hourGrids.get(grid);
  if (!state || state.period !== period || state.zone !== nowZone) {
    state = {period, hour, zone:nowZone};
    hourGrids.set(grid, state);
    grid.scrollTop = Number(offset);
  } else if (hour !== state.hour) {
    grid.scrollTop *= hour / state.hour;
    state.hour = hour;
  }
  if (nowZone === undefined) return false;
  if (!state.clock) {
    const options = {year:'numeric', month:'2-digit', day:'2-digit', hour:'2-digit', minute:'2-digit', hourCycle:'h23'};
    try {
      state.clock = new Intl.DateTimeFormat('en-US', {...options, timeZone:nowZone || undefined});
    } catch {
      state.clock = new Intl.DateTimeFormat('en-US', options);
    }
  }
  const parts = Object.fromEntries(state.clock.formatToParts(nowMs).map(p => [p.type, p.value]));
  const today = [parts.year, parts.month, parts.day].join('-');
  for (const date of grid.querySelectorAll('.w-timeline-date time')) {
    if (date.dateTime === today) date.setAttribute('aria-current','date');
    else date.removeAttribute('aria-current');
  }
  for (const line of grid.querySelectorAll('.w-timeline-now')) {
    line.hidden = line.parentElement.dataset.day !== today;
    if (!line.hidden) line.style.top = (Number(parts.hour) + parts.minute / 60) * hour + 'px';
  }
  return true;
}

// Keep each ui.Timer deadline across redraws. A hidden window holds its
// clocks and fires one overdue tick when it returns, just like a native view.
function viewTimers(surface, fire) {
  const win = surface.ownerDocument.defaultView;
  const clocks = new Map();
  let wake;
  let active = false;
  function refresh(visible) {
    active = visible;
    win.clearTimeout(wake);
    const now = win.performance.now();
    const seen = new Set();
    let next = Infinity;
    for (const node of surface.querySelectorAll('[data-timer][data-k]')) {
      const {k:key, lvl:level = 'root', restart, every, after} = node.dataset;
      const id = level + '/' + key;
      const seconds = Number(every) > 0 ? Number(every) : Number(after);
      if (!(seconds > 0 && Number.isFinite(seconds))) continue;
      seen.add(id);
      let clock = clocks.get(id);
      if (!clock || clock.restart !== restart || clock.every !== every || clock.after !== after) {
        clock = {key, level, restart, every, after, due:now + seconds * 1000};
        clocks.set(id, clock);
      }
      next = Math.min(next, clock.due);
    }
    for (const id of clocks.keys()) if (!seen.has(id)) clocks.delete(id);
    if (!visible || next === Infinity) return;
    wake = win.setTimeout(() => {
      const at = win.performance.now();
      for (const clock of clocks.values()) {
        if (clock.due > at) continue;
        clock.due = Number(clock.every) > 0 ? at + Number(clock.every) * 1000 : Infinity;
        // A tick can replace the whole view, including the remaining timers.
        fire({kind:'fire', event:'tick', key:clock.key, level:clock.level});
        break;
      }
      if (active) refresh(true);
    }, Math.min(2147483647, Math.max(1, next - now)));
  }
  return {refresh, dispose() { active = false; win.clearTimeout(wake); clocks.clear(); }};
}

// Refresh on mount and after every patch, then only at the next visible
// change. A finished timer and an ordinary app both have no deadline.
export function refreshTimeWidgets(surface, locale, nowMs = Date.now()) {
  let cadence = 0;
  const write = (node, value) => {
    if (node && node.textContent !== value) node.textContent = value;
  };
  for (const grid of surface.querySelectorAll('.w-timeline-grid[data-period]')) {
    if (refreshHours(grid, nowMs)) cadence = 60000;
  }
  for (const el of surface.querySelectorAll('.w-clock[data-zone]')) {
    const timeEl = el.querySelector('.w-clock-time');
    if (!timeEl) continue;
    const zone = el.dataset.zone;
    try {
      const opts = {hour: '2-digit', minute: '2-digit'};
      if (zone && zone !== 'Local') opts.timeZone = zone;
      write(timeEl, new Intl.DateTimeFormat(locale || undefined, opts).format(nowMs));
    } catch {
      write(timeEl, new Date(nowMs).toTimeString().slice(0, 5));
    }
    cadence = 60000;
  }
  const nowSec = Math.floor(nowMs / 1000);
  const pad = n => String(n).padStart(2, '0');
  for (const el of surface.querySelectorAll('.w-countdown[data-at]')) {
    const target = Number(el.dataset.at);
    if (!Number.isFinite(target)) continue;
    const total = Number(el.dataset.total);
    const left = target - nowSec;
    const seconds = total > 0 ? Math.max(0, left) : Math.abs(left);
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor(seconds / 60) % 60;
    const leading = hours ? hours + ':' + pad(minutes) : String(minutes);
    write(el.querySelector('.w-countdown-value'), leading + ':' + pad(seconds % 60));
    if (total > 0) {
      const ring = el.querySelector('.w-countdown-ring circle:last-child');
      if (ring) {
        const fraction = Math.min(1, seconds / total);
        ring.setAttribute('stroke-dashoffset', (100 * (1 - fraction)).toFixed(2));
        ring.setAttribute('stroke-opacity', seconds ? '1' : '0');
        ring.classList.toggle('urgent', total <= 60 && seconds > 0 && seconds <= 5);
      }
      if (seconds === 0) continue;
    }
    cadence = 1000;
  }
  return cadence ? cadence - nowMs % cadence : null;
}

// A day boundary and the unread marker can both precede one new reply.
// Ignore only those separators, never a second message or a page spacer.
function appendedReply(list, previous, last) {
  if (!previous || previous === last || !last?.matches('.w-msg')) return false;
  let i = list.childElementCount - 2;
  while (i >= 0 && list.children[i].classList.contains('w-day-sep')) i--;
  return list.children[i] === previous;
}

// Read both poses only when crossing between a greeting and a transcript. In landscape the
// transcript takes a line back by placing the pickers beside Send.
function draftPose(foot) {
  const panel = foot.querySelector('.w-col:has(> .w-row > textarea.w-rich-input):has(> .w-row + .w-row)') ?? foot;
  const button = panel.querySelector('textarea.w-rich-input + .w-btn.icon-only');
  const tools = panel === foot ? null : panel.querySelector(':scope > .w-row:has(> textarea.w-rich-input) + .w-row');
  return {
    panel, button, tools,
    bounds:panel.getBoundingClientRect(),
    send:button?.getBoundingClientRect(),
    firstTool:tools?.firstElementChild?.getBoundingClientRect(),
  };
}

// Measure before cancelling so a quick New chat or Send reverses from the
// visible position. Never cancel a menu, focus ring or attachment animation.
function departingDraft(foot) {
  const pose = draftPose(foot);
  pose.pane = foot.closest('.w-nav-main');
  for (const motion of foot.getAnimations({subtree:true})) {
    if (motion.id === 'draft-travel') motion.cancel();
  }
  return pose;
}

const draftTravel = {id:'draft-travel', duration:240, easing:'cubic-bezier(.2,.8,.2,1)'};

// New chat keeps the bottom corner under Send as the tool row travels.
// The empty field opens above it, so the much taller greeting and an old
// multiline draft never need to be measured again during the animation.
function welcomeDraft(foot, start) {
  // Switching to another thread can replace the old keyed footer.
  if (!foot.isConnected) foot = start.pane?.querySelector('.w-docked[data-centre] > .w-docked-foot:has(textarea.w-rich-input)');
  const dock = foot?.parentElement;
  if (!dock?.matches('.w-docked[data-centre]')) return;
  const greeting = dock.querySelector(':scope > .w-docked-content .w-empty.inline');
  if (!greeting) return;
  const end = draftPose(foot);
  if (!end.button || !start.send || !end.bounds.width) return;
  const scale = end.bounds.width / end.panel.offsetWidth || 1;
  const dy = (start.send.bottom - end.send.bottom) / scale;
  if (Math.abs(dy) <= 1) return;
  foot.animate([{translate:'0 ' + dy + 'px'}, {translate:'0 0'}], draftTravel);
  greeting.animate([{opacity:0, scale:.98}, {opacity:1, scale:1}], draftTravel);
  // In tall panes the suggestions follow the field in visual order.
  // Keep them below its moving edge, including for pointer hit testing.
  const prompts = greeting.parentElement.querySelector(':scope > .w-empty.inline + .w-col');
  if (prompts?.childElementCount && prompts.getBoundingClientRect().top >= end.bounds.bottom) {
    prompts.animate([{opacity:0, translate:'0 ' + dy + 'px'}, {opacity:1, translate:'0 0'}], draftTravel);
  }
}

function settleDraft(foot, start) {
  const transcript = foot.parentElement?.querySelector(':scope > :is(.w-conversation, .w-docked-content):has([data-follow-end])');
  if (!transcript) return;
  const end = draftPose(foot);
  const {panel, tools} = end;
  // Viewport coordinates include any zoom applied by the canvas.
  const scale = end.bounds.width / panel.offsetWidth || 1;
  const dy = (start.bounds.top - end.bounds.top) / scale;
  if (Math.abs(dy) <= 1) return;
  const timing = draftTravel;
  foot.animate([{translate:'0 ' + dy + 'px'}, {translate:'0 0'}], timing);
  // The first prompt has a taller field. Let the tools follow its bottom
  // edge without stretching the text or resizing the scrollport each frame.
  const extra = (start.bounds.height - end.bounds.height) / scale;
  const style = panel.ownerDocument.defaultView.getComputedStyle(panel);
  const stacked = start.firstTool && start.send && start.firstTool.top >= start.send.bottom;
  if (extra > 1 && start.firstTool && end.firstTool && end.send && end.firstTool.top < end.send.bottom &&
      (stacked || (end.button.offsetParent === panel && style.flexDirection === 'row'))) {
    const dx = (start.firstTool.left - end.firstTool.left) / scale;
    const lift = (start.firstTool.top - end.firstTool.top) / scale - dy;
    const padding = parseFloat(style.paddingBottom);
    // Keep the outer height constant for the transcript. When Send is
    // beside the pickers it follows the corner as the panel loses a row.
    const shrink = [
      {paddingBottom:padding + extra + 'px', marginBottom:-extra + 'px'},
      {paddingBottom:padding + 'px', marginBottom:'0px'},
    ];
    const slide = [{translate:dx + 'px ' + lift + 'px'}, {translate:'0 0'}];
    if (stacked) {
      // Clear Send before the tools rise into its old position.
      shrink.splice(1, 0, {paddingBottom:padding + lift + 'px', marginBottom:-lift + 'px', offset:.5});
      slide.splice(1, 0, {translate:'0 ' + lift + 'px', offset:.5});
      const sendX = (start.send.left - end.send.left) / scale;
      const sendY = (start.send.top - end.send.top) / scale - dy;
      end.button.animate([
        {translate:sendX + 'px ' + sendY + 'px'}, {translate:'0 0', offset:.5}, {translate:'0 0'},
      ], timing);
    }
    panel.animate(shrink, timing);
    tools.animate(slide, timing);
  } else if (extra > 1 && panel !== foot && panel.childElementCount === 2) {
    const gap = parseFloat(style.rowGap) || 0;
    panel.animate([
      {rowGap:gap + extra + 'px', marginBottom:-extra + 'px'},
      {rowGap:gap + 'px', marginBottom:'0px'},
    ], timing);
  }
  if (dy >= 0) return;
  // Reveal only the space above the moving composer. Clipping the viewport
  // leaves scroll anchoring, selection and the size of the reply untouched.
  transcript.animate([
    {clipPath:'inset(0 0 ' + -dy + 'px)', opacity:0},
    {opacity:1, offset:.85},
    {clipPath:'inset(0)', opacity:1},
  ], timing);
}

// Calendar opens the agenda for a date. In compact months the date owns
// the whole hit area and the agenda holds the individual event actions.
function prepareMonth(root) {
  for (const date of root.querySelectorAll('.w-timeline-month .w-month-date')) {
    const cell = date.parentElement;
    cell.classList.add('has-agenda');
    date.tabIndex = cell.classList.contains('selected') ? 0 : -1;
    const events = cell.querySelectorAll(':scope > .w-timeline-chip');
    if (!events.length) continue;
    const labels = Array.from(events, event => event.getAttribute('aria-label'));
    date.setAttribute('aria-description', labels.join(', '));
    const marks = date.ownerDocument.createElement('span');
    marks.className = 'w-day-marks';
    marks.setAttribute('aria-hidden', 'true');
    for (let i = 0; i < Math.min(events.length, 3); i++) {
      const dot = date.ownerDocument.createElement('span');
      dot.className = 'w-day-mark ' + (Array.from(events[i].classList).find(c => c.startsWith('tone-')) || '');
      marks.append(dot);
    }
    if (events.length > 3) marks.append('+');
    date.append(marks);
  }
}

function moveMonthFocus(ev) {
  if (ev.altKey || ev.ctrlKey || ev.metaKey || ev.shiftKey) return;
  const month = ev.target.closest('.w-timeline-month, .w-mini-month');
  const dates = Array.from(month.querySelectorAll('.w-month-date, .w-mini-day'));
  const index = dates.indexOf(ev.target);
  const forward = month.matches(':dir(rtl)') ? -1 : 1;
  const step = {ArrowLeft:-forward, ArrowRight:forward, ArrowUp:-7, ArrowDown:7,
    Home:-(index % 7), End:6 - index % 7}[ev.key];
  if (step == null) return;
  ev.preventDefault();
  const target = dates[index + step];
  if (!target) return;
  ev.target.tabIndex = -1;
  target.tabIndex = 0;
  target.focus();
}

// Compare before shortening. Keep long prompts out of the DOM attributes.
const promptText = new WeakMap();
function promptLabel(text) {
  if (text.length <= 160) return text;
  const stop = text.lastIndexOf(' ', 159);
  return text.slice(0, stop >= 120 ? stop : /[\uD800-\uDBFF]/.test(text[158]) ? 158 : 159) + '…';
}

// Repeated questions often differ only after the first line.
function distinguishPrompts(rail) {
  const shared = new Map();
  for (const button of rail.children) shared.set(promptText.get(button), 0);
  // In lexical order a longest common prefix is always beside its match.
  // Compare distinct titles so repeated turns get the same preview.
  const entries = [...shared.keys()].sort();
  for (let i = 1; i < entries.length; i++) {
    const a = entries[i-1], b = entries[i];
    let n = 0;
    while (n < a.length && a[n] === b[n]) n++;
    if (n < 28) continue;
    const end = a.lastIndexOf(' ', n - 1);
    shared.set(a, Math.max(shared.get(a), end));
    shared.set(b, Math.max(shared.get(b), end));
  }
  for (const button of rail.children) {
    const text = promptText.get(button);
    let title = promptLabel(text);
    const end = shared.get(text);
    // Both pickers can wrap. Keep more context for short
    // suffixes and avoid an ellipsis that saves only a few letters.
    const suffixLength = text.length - end - 1;
    const start = end && text.lastIndexOf(' ', Math.max(16, 52 - suffixLength - 3));
    if (start > 0 && end - start >= 12) {
      const preview = promptLabel(text.slice(0, start) + ' … ' + text.slice(end + 1, end + 162));
      if (text.length > 160) title = preview;
      if (button.dataset.preview !== preview) button.dataset.preview = preview;
    } else {
      button.removeAttribute('data-preview');
    }
    if (button.getAttribute('aria-label') !== title) button.setAttribute('aria-label', title);
  }
}

// Keep only prompts reachable in the loaded page. Reuse the controls as
// text streams so the reader can keep exploring the index uninterrupted.
function updatePrompts(list, rail) {
  const prompts = [];
  let changed = false;
  for (const body of list.querySelectorAll(':scope > .w-msg[data-mine] > .w-reading')) {
    const text = body.textContent.trim().replace(/\s+/g, ' ');
    if (!text) continue;
    let button = rail.children[prompts.length];
    if (!button) {
      button = list.ownerDocument.createElement('button');
      button.type = 'button';
      button.dataset.prompt = prompts.length;
      button.tabIndex = -1;
      rail.append(button);
    }
    if (promptText.get(button) !== text) {
      button.removeAttribute('aria-description');
      promptText.set(button, text);
      changed = true;
    }
    prompts.push(body.parentElement);
  }
  if (rail.childElementCount > prompts.length) {
    while (rail.childElementCount > prompts.length) rail.lastElementChild.remove();
    changed = true;
  }
  if (changed) distinguishPrompts(rail);
  return prompts;
}

// Give the transcript and its navigation separate hit areas. Compose the
// detached tree before reconciliation so the live scroller, draft and
// focused controls stay mounted while a reply streams.
function composeHistory(root, assistant) {
  for (const jump of root.querySelectorAll('.w-vlist[data-follow-end] + .w-history-jump')) {
    const pane = jump.closest('.w-docked-content, .w-scroll, .w-nav-content');
    if (!pane?.matches('.w-docked > .w-docked-content')) continue;
    // A reader can follow the current step without giving up their place.
    // Only the last page knows what's running. Never copy action controls
    // or add a second live region to the navigation row.
    const list = jump.parentElement.querySelector(':scope > .w-vlist[data-follow-end]:has(+ .w-history-jump)');
    const latest = jump.querySelector('[data-jump="latest"]');
    if (latest?.querySelector('.tilo-glyph') && !latest.title) latest.title = latest.textContent.trim();
    const {rowStart, rowCount, rowTotal} = list.dataset;
    if (latest && (!rowTotal || Number(rowStart) + Number(rowCount) >= Number(rowTotal))) {
      const reply = list.lastElementChild;
      const call = ':scope.w-msg[data-agent] > .w-col > .w-col > ';
      const requests = reply?.querySelectorAll(call + '.w-card:not(.interactive) > .w-card-head > .w-card-title');
      const request = requests?.[0];
      const steps = request ? requests : reply?.querySelectorAll(call + '.w-row > .w-spinner.inline + .w-text.role-caption.fill');
      const step = steps?.[0];
      if (step?.textContent.trim()) {
        const label = pane.ownerDocument.createElement('span');
        label.className = 'w-current-step';
        label.dir = 'auto';
        label.textContent = step.textContent.trim();
        if (request) {
          const card = request.closest('.w-card');
          card.dataset.stepRequest = '';
          card.tabIndex = -1;
          const review = pane.ownerDocument.createElement('button');
          review.type = 'button';
          review.className = 'w-btn';
          review.dataset.jump = 'review';
          const reason = card.querySelector(':scope > .w-card-body > .role-subheading')?.textContent.trim();
          if (reason) {
            const summary = pane.ownerDocument.createElement('span');
            summary.className = 'w-request-reason';
            summary.dir = 'auto';
            summary.textContent = reason;
            review.title = label.textContent + ' — ' + reason;
            label.append(summary);
          }
          review.append(label);
          // Keep the existing keyboard target in its original slot when
          // a request arrives while the reader is about to return.
          jump.append(review);
        } else {
          if (steps.length === 1) step.dataset.liveStep = '';
          const action = pane.ownerDocument.createElement('span');
          action.className = 'w-jump-action';
          action.textContent = latest.textContent.trim();
          const ring = pane.ownerDocument.createElement('span');
          ring.className = 'w-spinner-ring';
          ring.setAttribute('aria-hidden', 'true');
          latest.title = action.textContent + ' — ' + label.textContent;
          latest.replaceChildren(action, ring, label, ...latest.querySelectorAll(':scope > .tilo-glyph'));
        }
        if (steps.length > 1) {
          const more = pane.ownerDocument.createElement('span');
          more.className = 'w-parallel-count';
          more.textContent = '+' + (steps.length - 1);
          label.after(more);
        }
      }
    }
    const history = pane.ownerDocument.createElement('div');
    history.className = 'w-conversation';
    pane.replaceWith(history);
    history.append(pane, jump);
    if (assistant) {
      const rail = history.ownerDocument.createElement('nav');
      rail.className = 'w-prompts';
      if (list.dataset.questions) {
        rail.setAttribute('aria-label', list.dataset.questions);
        const toggle = history.ownerDocument.createElement('button');
        toggle.type = 'button';
        toggle.className = 'w-btn w-prompt-toggle';
        toggle.textContent = list.dataset.questions;
        toggle.setAttribute('aria-expanded', 'false');
        jump.prepend(toggle);
      }
      history.append(rail);
    }
    pane.tabIndex = -1;
    // The resource link and its disclosure are separate keyboard stops.
    const toggles = '.w-msg[data-agent] .w-col:has(> .w-drag-source[data-resource]) + .w-btn:is([data-icon="chevron-down"],[data-icon="chevron-up"])';
    for (const toggle of pane.querySelectorAll(toggles)) {
      toggle.setAttribute('aria-expanded', String(toggle.dataset.icon === 'chevron-up'));
      toggle.dataset.resultToggle = '';
    }
    // A step's title names the work. Announce that text once, leaving
    // the rotating ring decorative even as the elapsed time updates.
    for (const title of pane.querySelectorAll('.w-msg[data-agent] .w-spinner.inline + .w-text.role-caption')) {
      title.parentElement.querySelector(':scope > .w-spinner.inline').setAttribute('aria-hidden', 'true');
      title.setAttribute('role', 'status');
    }
  }
}

// A window cut through a group does not know its size. Leave those
// headings in the flat list until the entire run is available.
function groupOverview(list) {
  if (!list.querySelector(':scope > .w-list-group-head') || list.querySelector(':scope > .w-vlist-spacer')) return;
  const doc = list.ownerDocument;
  const seen = new Map();
  const items = [...list.children];
  for (let i = 0; i < items.length;) {
    const heading = items[i++];
    if (!heading.classList.contains('w-list-group-head')) continue;
    const start = i;
    while (items[i]?.classList.contains('w-list-item')) i++;
    const rows = items.slice(start, i);
    if (!rows.length) continue;
    const group = doc.createElement('details');
    group.className = 'w-disclosure w-list-group';
    const date = heading.querySelector('time')?.dateTime;
    const tail = heading.hasAttribute('data-tail');
    const key = date ? 'day:' + date : (tail ? 'tail:' : 'words:') + heading.textContent;
    const index = seen.get(key) ?? 0;
    seen.set(key, index + 1);
    group.dataset.k = 'group:' + index + ':' + key;
    group.open = !tail || rows.some(row => row.querySelector('.w-open-item[aria-current]'));
    const summary = doc.createElement('summary');
    summary.className = 'w-disclosure-header';
    const arrow = doc.createElement('span');
    arrow.className = 'w-disclosure-chevron';
    arrow.setAttribute('aria-hidden', 'true');
    const count = doc.createElement('span');
    count.className = 'w-group-count';
    // The viewer's completed rows can stay until they leave this view.
    // Use the original due date for a finished group, never a completion
    // date inferred from it. A windowed slice is excluded above.
    const due = heading.dataset.dueDate;
    const done = due ? rows.reduce((n, row) => n + Number(row.classList.contains('done')), 0) : 0;
    if (done === rows.length) {
      heading.classList.remove('tone-danger');
      heading.querySelector('time').textContent = due;
      count.classList.add('complete');
    }
    count.textContent = done ? done + '/' + rows.length : String(rows.length);
    heading.before(group);
    summary.append(arrow, heading, count);
    group.append(summary, ...rows);
  }
}

// A standard list owns the open item. Its title is a native button so
// checkboxes and trailing controls remain independent keyboard stops.
function composeOverview(root) {
  for (const list of root.querySelectorAll('.w-nav-overview .w-vlist[data-opens-item]')) {
    const overview = list.closest('.w-nav-overview');
    if (overview.closest('.w-nav-shell') !== list.closest('.w-nav-shell')) continue;
    const columns = overview.parentElement;
    const back = columns.querySelector(':scope > .w-nav-main > .w-nav-head > .w-nav-head-lead > .w-list-back');
    // A pushed resource has its own Back action. Keep the sidebar control
    // with the list and let the detail own the only header over its content.
    const detail = columns.querySelector(':scope > .w-nav-main > .w-nav-content > .w-nav-shell[data-record]');
    const page = detail?.querySelector(':scope > .w-nav-columns > .w-nav-main');
    const close = page?.querySelector(':scope > .w-nav-head > .w-nav-head-lead > [data-a="back"]');
    if (close) {
      columns.classList.add('showing-item');
      list.dataset.openItem = detail.dataset.record;
      close.classList.add('w-detail-back', 'icon-only');
      const header = back?.closest('.w-nav-head');
      const lead = back?.parentElement;
      const title = overview.querySelector(':scope > .w-nav-pane-head > .w-nav-pane-title-wrap');
      const head = close.closest('.w-nav-head');
      const heading = head.querySelector('.w-nav-title');
      const field = page.querySelector(':scope > .w-nav-content .w-input.title');
      const namedDocument = field && field.value && field.value === heading?.textContent;
      const destination = title?.querySelector('.w-nav-pane-title')?.textContent;
      // The app name and the folder can differ (Mail / Drafts). When
      // the editor names itself, Back goes to the visible folder.
      if (destination && header?.childElementCount === 1 &&
          !lead.querySelector(':scope > :not(.w-sidebar-toggle,.w-list-back,.w-nav-title)') &&
          (namedDocument || lead.querySelector('.w-nav-title')?.textContent === destination)) {
        const toggle = lead.querySelector('.w-sidebar-toggle');
        const collection = page.querySelector(':scope > .w-nav-content[data-kind="list"], :scope > .w-nav-content > .w-scroll > .w-board');
        if (collection || (destination && heading?.textContent === destination && head.querySelector('.w-view-tabs'))) {
          // A list or board already shows the collection. Give it the overview's
          // width and keep the drawer and Back in the remaining header.
          overview.hidden = true;
          const rows = collection?.querySelector(':scope > .w-docked > .w-docked-content > .w-vlist[data-opens-item]');
          if (rows) {
            // This collection has no adjacent detail bound to its open state.
            // Activate the resource through the list to push its page.
            rows.dataset.opensItem = 'activate';
          }
          // On phones the renderer puts view choices in More. Keep the
          // collection's own switcher in the space the overview released.
          const tabs = head.querySelector(':scope > .w-nav-actions > .w-overflow-menu > .w-menu-popup > .w-view-tabs');
          const inline = head.querySelector(':scope > .w-nav-actions > .w-view-tabs');
          if (inline) {
            // Optional actions (for example Search) can change per view.
            // Keep the switcher in the same place between title and actions.
            const actions = inline.parentElement;
            actions.before(inline);
            const search = actions.querySelector(':scope > button[data-a="search"]');
            if (search) actions.prepend(search);
          } else if (tabs) {
            const popup = tabs.parentElement;
            head.append(tabs);
            if (!popup.childElementCount) popup.parentElement.remove();
          }
          if (toggle) {
            toggle.setAttribute('data-outer-nav','');
            close.before(toggle);
          }
        } else {
          if (toggle && !title.querySelector('.w-sidebar-toggle')) title.prepend(toggle);
          // The editable title already names the document. Name the
          // destination on Back instead of repeating the title above it.
          if (namedDocument) {
            close.classList.add('named');
            close.setAttribute('aria-label', destination);
            heading.remove();
          }
        }
        header.remove();
      }
    } else if (back && list.hasAttribute('data-open-item')) {
      columns.classList.add('showing-item');
      back.dataset.list = list.dataset.k;
      // A document already names itself in its editable title. In one column
      // use the header to tell the reader where Back will take them.
      const title = back.parentElement.querySelector('.w-nav-title')?.textContent;
      const field = columns.querySelector(':scope > .w-nav-main > .w-nav-content .w-input.title');
      if (title && title === field?.value) back.classList.add('named');
    }
    composeListRows(list);
  }
  // A collection in a page (for example the agenda below a month) has
  // no overview pane. Its own activate handler opens the row resource.
  for (const list of root.querySelectorAll('.w-nav-main .w-vlist[data-opens-item="activate"]')) {
    if (list.closest('.w-nav-main, .w-nav-overview').matches('.w-nav-main')) composeListRows(list);
  }
}

function composeListRows(list) {
  for (const item of list.querySelectorAll(':scope > .w-list-item[data-resource]')) {
    const row = item.querySelector(':scope > .w-list-row:not(.interactive)');
    const title = row?.querySelector(':scope > .w-row-main > .w-row-title-line > .w-row-title');
    if (!title) continue;
    const button = title.ownerDocument.createElement('button');
    button.type = 'button';
    button.className = 'w-row-title w-open-item';
    button.append(...title.childNodes);
    title.replaceWith(button);
    row.classList.add('interactive');
    if (list.dataset.openItem === item.dataset.resource) {
      button.setAttribute('aria-current', 'true');
      row.classList.add('selected');
    }
  }
  groupOverview(list);
}

// Only reveal inside the list. A task can be in a zoomed card on a
// scrollable desktop and moving the outer viewport loses the reader's place.
function revealOverviewRow(button) {
  const pane = button.closest('.w-docked-content, .w-scroll, .w-nav-pane-body');
  if (!pane) return;
  const view = pane.getBoundingClientRect();
  const scale = view.height / pane.offsetHeight;
  if (!scale) return;
  const row = (button.closest('.w-list-row') ?? button).getBoundingClientRect();
  const group = button.closest('.w-list-group');
  const head = group?.firstElementChild;
  // A pinned heading can appear visible hundreds of rows from its
  // actual position. Bring the start back before folding those rows.
  if (head === button) {
    const delta = group.getBoundingClientRect().top - row.top;
    if (delta < -scale) {
      pane.scrollBy({top:delta / scale, behavior:'instant'});
      return;
    }
  }
  const inset = head && head !== button ? head.offsetHeight * scale : 0;
  const gap = Math.min(4 * scale, Math.max(0, (view.height - inset - row.height) / 2));
  const dy = Math.min(0, row.top - view.top - inset - gap) || Math.max(0, row.bottom - view.bottom + gap);
  if (Math.abs(dy) >= scale) pane.scrollBy({top:dy / scale, behavior:'instant'});
}

function focusOverviewRow(button) {
  button.focus({preventScroll:true});
  if (!button.matches('.w-list-group :is(.w-open-item, .w-row-check):focus-visible')) revealOverviewRow(button);
}

// A direct jump needs the full scroll range now. Fade the revealed rows
// without animating their height underneath the destination.
function openOverviewRow(button, focus) {
  const group = button.closest('.w-list-group:not([open])');
  if (group) {
    group.dataset.revealing = '';
    group.open = true;
  }
  if (focus) focusOverviewRow(button);
  else revealOverviewRow(button);
  if (group) delete group.dataset.revealing;
}

// A resource can move between sections, e.g. from active jobs to history.
// Its action keys belong to the new section. Never move an old control or
// its handler there. Follow the resource within this scrolling panel only.
const cardMotions = new WeakMap();
const groupedCard = ':scope > .w-col > .w-col > .w-card.interactive[data-resource]';
function updateCardGroups(pane, next, active, preserveInputValue) {
  const current = [...pane.querySelectorAll(groupedCard)];
  const incoming = next.querySelectorAll(groupedCard);
  const doc = pane.ownerDocument;
  const focused = active?.closest?.('.w-card.interactive[data-resource]');
  const follow = focused && current.includes(focused);
  // Streaming progress and menu changes normally leave the order alone.
  // Avoid layout reads for these, and bound measurements for long lists.
  const moved = current.length !== incoming.length || current.some((card, i) =>
    card.dataset.resource !== incoming[i].dataset.resource ||
    card.parentElement.dataset.k !== incoming[i].parentElement.dataset.k);
  // Opening an inline reply changes a card's height without moving it
  // between groups. Measure neighbours only on open/close, never per edit.
  const editor = 'textarea.w-rich-input[data-submit]';
  const nextCard = follow && (moved
    ? [...incoming].find(card => card.dataset.resource === focused.dataset.resource)
    : incoming[current.indexOf(focused)]);
  const composing = follow && !!focused.querySelector(editor);
  const opens = nextCard && !composing && active.matches('button') && !!nextCard.querySelector(editor);
  const closes = composing && !nextCard?.querySelector(editor);
  const animate = (moved || opens || closes) && current.length <= 100 && incoming.length <= 100 &&
    !doc.defaultView.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const before = new Map();
  if (animate || (follow && moved)) {
    const view = pane.getBoundingClientRect();
    for (const card of animate ? current : [focused]) {
      const rect = card.getBoundingClientRect();
      if (rect.bottom > view.top && rect.top < view.bottom) {
        before.set(card.dataset.resource, {card, top:rect.top});
      }
    }
    // Sample an interrupted transition at its current position, then
    // measure the new destination without the old translate applied.
    for (const card of current) cardMotions.get(card)?.cancel();
  }
  morphChildren(pane, next, active, preserveInputValue);
  const restore = follow && !active.isConnected && doc.activeElement === doc.body;
  if (!restore && !before.size) return;
  const cards = [...pane.querySelectorAll(groupedCard)];
  if (restore || (follow && moved && doc.activeElement === active)) {
    const matches = cards.filter(card => card.dataset.resource === focused.dataset.resource);
    if (matches.length === 1) {
      const field = opens && restore && matches[0].querySelector(editor);
      if (restore) (field || matches[0]).focus({preventScroll:true});
      if (field) {
        field.setSelectionRange(field.value.length, field.value.length);
        revealOverviewRow(field);
      }
      // A user may have scrolled away from their last keyboard target.
      if (!field && before.has(focused.dataset.resource)) revealOverviewRow(matches[0]);
    }
  }
  if (!animate || !before.size) return;
  const view = pane.getBoundingClientRect();
  const scale = view.height / pane.offsetHeight;
  if (!scale) return;
  const moves = [];
  for (const card of cards) {
    const from = before.get(card.dataset.resource);
    if (!from) continue;
    const rect = card.getBoundingClientRect();
    if (rect.bottom <= view.top || rect.top >= view.bottom) continue;
    const distance = (from.top - rect.top) / scale;
    if (Math.abs(distance) < 1) continue;
    // A card crossing sections settles at its new heading without flying
    // across unrelated actions. Neighbours close the gap together.
    const cross = from.card !== card;
    const limit = cross ? 10 : 36;
    const dy = Math.sign(distance) * Math.min(limit, Math.abs(distance));
    moves.push([card, dy, cross]);
  }
  for (const [card, dy, cross] of moves) settleCard(card, 0, dy, cross);
}

// Start an interrupted move at its painted position. Keep the action and
// focus on the live control throughout the transition.
const cardTiming = {id:'card-settle', duration:190, easing:'cubic-bezier(.2,.8,.2,1)'};
function settleCard(card, dx, dy, fade, raised = false) {
  const frames = [
    {translate:dx+'px '+dy+'px', opacity:fade ? .55 : 1},
    {translate:'0 0', opacity:1},
  ];
  if (raised) {
    frames[0].zIndex = frames[1].zIndex = '1';
    frames[0].boxShadow = 'var(--board-lift)';
    frames[1].boxShadow = 'none';
  }
  playCardMotion(card, frames);
}
function playCardMotion(card, frames) {
  const motion = card.animate(frames, cardTiming);
  cardMotions.set(card, motion);
  motion.onfinish = motion.oncancel = () => {
    if (cardMotions.get(card) === motion) cardMotions.delete(card);
  };
}

// The editor and the overview can be visible together. A move between
// days replaces the row's parent. Follow the same control only when the
// move itself detached it, leaving an active editor and its caret alone.
function updateOverview(list, next, active, preserveInputValue) {
  const previous = list.hasAttribute('data-open-item') && list.querySelector('.w-open-item[aria-current]');
  const focused = active?.matches?.('.w-open-item, .w-row-check') &&
    active.closest('.w-vlist') === list && active.closest('.w-list-item')?.dataset.resource;
  morphChildren(list, next, active, preserveInputValue);
  if (focused && !active.isConnected && list.ownerDocument.activeElement === list.ownerDocument.body) {
    const row = [...list.querySelectorAll('.w-list-item[data-resource]')].find(item => item.dataset.resource === focused);
    const control = row?.querySelector(active.matches('.w-open-item') ? '.w-open-item' : '.w-row-check');
    if (control) {
      openOverviewRow(control, true);
      return;
    }
  }
  if (!list.hasAttribute('data-open-item') || previous?.isConnected && previous.hasAttribute('aria-current')) return;
  const current = list.querySelector('.w-open-item[aria-current]');
  if (current) openOverviewRow(current, false);
}

// Resolve grid tracks only on keyboard navigation. A split resize can
// change the column count without a new reading from the app.
function cardGridKey(event) {
  const {target, key} = event;
  if (event.altKey || event.metaKey || event.shiftKey ||
      !target.matches?.('.w-grid > .w-card.interactive[tabindex]')) return;
  const edge = key === 'Home' || key === 'End';
  if (!edge && (event.ctrlKey || !['ArrowLeft','ArrowRight','ArrowUp','ArrowDown'].includes(key))) return;
  const grid = target.parentElement;
  const style = getComputedStyle(grid);
  // auto-fit resolves to one pixel length per track, including empty ones.
  const columns = style.gridTemplateColumns.split(' ').length;
  const cards = grid.children;
  const index = Array.prototype.indexOf.call(cards, target);
  const start = index - index % columns;
  const end = Math.min(start + columns, cards.length) - 1;
  let destination;
  if (key === 'Home') destination = event.ctrlKey ? 0 : start;
  else if (key === 'End') destination = event.ctrlKey ? cards.length - 1 : end;
  else if (key === 'ArrowUp') destination = index - columns;
  else if (key === 'ArrowDown') {
    // A short final row may have no card directly underneath this one.
    // Reach its nearest card, then stop at the bottom without moving sideways.
    if (end === cards.length - 1) return;
    destination = Math.min(index + columns, cards.length - 1);
  } else {
    const forward = (key === 'ArrowRight') !== (style.direction === 'rtl');
    destination = forward ? Math.min(index + 1, end) : Math.max(index - 1, start);
  }
  const next = cards[destination];
  event.preventDefault();
  if (next && next !== target && next.matches('.w-card.interactive[tabindex]:not([aria-disabled=true])')) {
    next.focus({preventScroll:true});
    next.scrollIntoView({block:'nearest', inline:'nearest'});
  }
}

// Browse headings and visible rows without opening a document on each
// keystroke. Enter, Space, Tab and modified shortcuts remain native.
function overviewKey(event) {
  const item = event.target;
  if (event.altKey || event.metaKey || event.ctrlKey || event.shiftKey ||
      !item.matches?.('.w-open-item, .w-list-group > summary')) return;
  const list = item.closest('.w-vlist[data-opens-item]');
  if (!list) return;
  const key = event.key;
  const group = item.closest('.w-list-group');
  if (group && (key === 'ArrowRight' || key === 'ArrowLeft')) {
    const expand = (key === 'ArrowRight') !== group.matches(':dir(rtl)');
    if (item.tagName !== 'SUMMARY') {
      if (expand) return;
      focusOverviewRow(group.firstElementChild);
    } else if (expand && group.open) {
      const first = group.querySelector('.w-open-item');
      if (first) focusOverviewRow(first);
    } else if (group.open !== expand) item.click();
    event.preventDefault();
    return;
  }
  if (!['ArrowUp','ArrowDown','Home','End'].includes(key)) return;
  const stops = [...list.querySelectorAll(
    ':scope > .w-list-group > summary, :scope > .w-list-group[open] > .w-list-item .w-open-item, :scope > .w-list-item .w-open-item')];
  const i = stops.indexOf(item);
  if (i < 0) return;
  event.preventDefault();
  const target = key === 'Home' ? 0 : key === 'End' ? stops.length - 1 : i + (key === 'ArrowUp' ? -1 : 1);
  if (stops[target]) focusOverviewRow(stops[target]);
}

// Keep a conversation traversable with Tab. Only group the direct message
// actions, leaving embedded views and the menus they open to own their keys.
const messageActions = '[data-dialogue] > .w-msg > :is(.w-hover-toolbar, .w-row:has(> button[data-icon="reply"]))';
const actionButtons = ':scope > button.icon-only:not([hidden]), :scope > .w-menu-wrap > button.icon-only[aria-haspopup="menu"]:not([hidden])';
function messageToolbar(button) {
  if (!button?.matches?.('button.icon-only')) return null;
  const parent = button.parentElement;
  const row = parent?.matches('.w-menu-wrap') ? parent.parentElement : parent;
  return row?.matches(messageActions) ? row : null;
}

// One caption for the whole conversation. Native anchor positioning keeps
// it attached through streaming and resizing without measuring every reply.
function conversationHints(surface) {
  const doc = surface.ownerDocument, win = doc.defaultView;
  const hint = doc.createElement('div');
  if (!hint.showPopover || !win.CSS.supports('position-area: top span-all') ||
      !win.CSS.supports('justify-self: anchor-center')) return;
  hint.className = 'w-action-hint';
  hint.popover = 'manual';
  hint.dir = 'auto';
  // The button itself already has this accessible name.
  hint.setAttribute('aria-hidden', 'true');
  let owner, timer, title, key;
  function close() {
    win.clearTimeout(timer);
    if (!owner) return;
    doc.removeEventListener('keydown', onKey, true);
    win.removeEventListener('blur', close);
    if (title && !owner.hasAttribute('title') && owner.dataset.k === key) owner.title = title;
    owner = null;
    hint.remove();
  }
  function composer(button) {
    if (!button?.matches('button.icon-only:not([data-uploading])') || button.closest('.w-popover-body')) return null;
    return button.closest('.w-docked-foot .w-col:has(> .w-row > textarea.w-rich-input), .w-card:has(> .w-card-body > textarea.w-rich-input[data-submit])');
  }
  function show() {
    if (!owner?.isConnected || !surface.contains(owner) || owner.matches(':disabled, [aria-expanded=true]')) return close();
    title = owner.title;
    hint.textContent = title || owner.getAttribute('aria-label');
    if (!hint.textContent) return close();
    // Keep the last line readable. A trailing action row leaves its
    // opposite end free. Actions in the byline get their own label above.
    const row = messageToolbar(owner);
    const draft = !row && composer(owner);
    if (!row && !draft) return close();
    const beside = row?.matches('.w-row') && win.getComputedStyle(row).gridColumnStart === 'auto';
    hint.toggleAttribute('data-beside', !!beside);
    hint.toggleAttribute('data-rtl', owner.matches(':dir(rtl)'));
    // Keep the label above the whole draft, including wrapped lines.
    const inset = draft ? owner.getBoundingClientRect().top - draft.getBoundingClientRect().top : 0;
    hint.style.marginTop = hint.style.marginBottom = Math.max(7, 7 + inset) + 'px';
    owner.removeAttribute('title');
    surface.parentElement.append(hint);
    hint.showPopover({source:beside ? row : owner});
  }
  function enter(button, keyboard) {
    if ((!messageToolbar(button) && !composer(button)) || button.closest('[popover]')) return;
    const warm = hint.isConnected;
    close();
    owner = button;
    key = button.dataset.k;
    title = '';
    doc.addEventListener('keydown', onKey, true);
    win.addEventListener('blur', close);
    if (keyboard || warm) show();
    else timer = win.setTimeout(show, 380);
  }
  surface.addEventListener('pointerover', e => {
    if (e.pointerType === 'mouse' && !e.buttons && !owner?.matches(':focus-visible')) {
      const button = e.target.closest('button');
      if (button !== owner) enter(button, false);
    }
  });
  surface.addEventListener('pointerout', e => {
    if (owner?.contains(e.target) && !owner.contains(e.relatedTarget) && !owner.matches(':focus-visible')) {
      const next = e.relatedTarget?.closest?.('button');
      if (!messageToolbar(next) && !composer(next)) close();
    }
  });
  surface.addEventListener('focusin', e => {
    if (e.target.matches(':focus-visible')) enter(e.target, true);
  });
  surface.addEventListener('focusout', e => { if (owner === e.target) close(); });
  surface.addEventListener('pointerdown', close, true);
  surface.addEventListener('scroll', close, true);
  function onKey(e) {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Escape' && hint.isConnected) {
      e.preventDefault();
      e.stopPropagation();
    }
    close();
  }
  return {close, refresh() {
    if (!owner) return;
    if (!surface.contains(owner) || owner.dataset.k !== key || owner.matches(':disabled, [aria-expanded=true]')) return close();
    if (hint.isConnected) {
      title = owner.title;
      hint.textContent = title || owner.getAttribute('aria-label');
      owner.removeAttribute('title');
    }
  }};
}

function messageStop(row) {
  const buttons = [...row.querySelectorAll(actionButtons)].filter(b => b.matches(':enabled'));
  const current = buttons.find(b => b === row.ownerDocument.activeElement) ??
    buttons.find(b => b.tabIndex === 0) ?? buttons[0];
  for (const button of buttons) {
    const index = button === current ? 0 : -1;
    if (button.tabIndex !== index) button.tabIndex = index;
  }
}

// Move focus in visual order without taking the modified keys used to reorder items.
function navigateStrip(event, lane, shortcut, vertical = false, select = false, turnPage) {
  if (event.defaultPrevented || event.isComposing || event.shiftKey || event.ctrlKey ||
      event.altKey || event.metaKey) return;
  const direction = vertical ? {ArrowUp:-1, ArrowDown:1} : {ArrowLeft:-1, ArrowRight:1};
  const step = Object.hasOwn(direction, event.key) ? direction[event.key] : 0;
  const page = event.key === 'PageDown' ? 1 : event.key === 'PageUp' ? -1 : 0;
  if (page && turnPage) {
    if (turnPage(lane, page, event.target)) event.preventDefault();
    return;
  }
  let jump = 0;
  if (page && lane.matches('.w-chrome-body .strip')) {
    const span = vertical ? lane.clientHeight : lane.clientWidth;
    const extent = vertical ? lane.scrollHeight : lane.scrollWidth;
    if (extent > span) {
      // Count resting slots, leaving one in common between pages.
      const slot = event.target.closest('.w-layer');
      const size = vertical ? slot?.offsetHeight : slot?.offsetWidth;
      if (size) jump = page * Math.max(1, Math.floor(span / size) - 1);
    }
  }
  if (!step && !jump && event.key !== 'Home' && event.key !== 'End') return;
  const buttons = [...lane.querySelectorAll(shortcut)].filter(b => b.matches(':enabled') && b.getClientRects().length);
  const index = buttons.indexOf(event.target);
  if (index < 0) return;
  const rtl = !vertical && lane.matches(':dir(rtl)');
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 :
    select ? (index + (rtl ? -step : step) + buttons.length) % buttons.length :
    Math.max(0, Math.min(buttons.length - 1, index + jump + (rtl ? -step : step)));
  event.preventDefault();
  // The dock reveals the resting slot itself. Browser focus scrolling
  // centres the moving face and can skip several neighbours in one step.
  const dock = lane.matches('.w-chrome-body .strip') && buttons[next].matches('.w-magnify > button');
  buttons[next].focus({preventScroll:dock});
  if (select && !buttons[next].classList.contains('active')) buttons[next].click();
  return buttons[next];
}

// Keep a short row label in view when reading across a wide answer. A
// long first column (a URL, for instance) must itself remain scrollable.
// Observe the first cell as well as the table: streaming can redistribute
// column widths without changing the overall width.
function readingTables(surface) {
  const win = surface.ownerDocument.defaultView;
  let watched = new Set();
  const observer = new win.ResizeObserver(entries => {
    const wraps = new Set();
    for (const {target} of entries) {
      const wrap = target.closest('.w-table-wrap');
      if (wrap && watched.has(wrap)) wraps.add(wrap);
    }
    const changes = [];
    for (const wrap of wraps) {
      const first = wrap.firstElementChild?.rows?.[0]?.cells[0];
      const width = wrap.clientWidth;
      const pin = first && wrap.scrollWidth > width && first.offsetWidth <= width * .4;
      changes.push([wrap, !!pin]);
    }
    for (const [wrap, pin] of changes) wrap.toggleAttribute('data-pin-first', pin);
  });
  return {
    refresh() {
      const next = new Set();
      for (const wrap of surface.querySelectorAll('.w-reading > .w-table-wrap')) {
        const table = wrap.firstElementChild;
        const first = table?.rows?.[0]?.cells[0];
        if (!first) {
          wrap.removeAttribute('data-pin-first');
          continue;
        }
        next.add(wrap);
        next.add(table);
        next.add(first);
      }
      for (const node of watched) if (!next.has(node)) observer.unobserve(node);
      for (const node of next) if (!watched.has(node)) observer.observe(node);
      watched = next;
    },
    disconnect() { observer.disconnect(); watched.clear(); },
  };
}

// The server splits a filename near its middle. When even the first
// half would ellipsize, move the excess onto the line with the suffix.
// Read the shaped text in a batch before changing any row.
function pathLines(surface) {
  const win = surface.ownerDocument.defaultView;
  const splits = new WeakMap();
  let graphemes;
  const observer = new win.ResizeObserver(entries => {
    const changes = [];
    for (const {target:label, contentRect} of entries) {
      if (!contentRect.width) continue;
      const first = label.firstElementChild;
      const second = label.lastElementChild?.firstElementChild;
      if (!second || !first.firstChild) continue;
      const prefix = first.textContent, tail = second.textContent;
      const prior = splits.get(label);
      const saved = prior?.prefix === prefix && prior.tail === tail ? prior : null;
      if (!saved && first.scrollWidth <= first.clientWidth) continue;
      const name = prefix + tail;
      const middle = saved?.middle ?? prefix.length;
      // Measure both runs at their current scale, including canvas zoom.
      const width = label.getBoundingClientRect().width;
      const range = label.ownerDocument.createRange();
      const measure = (node, end) => {
        range.setStart(node, 0);
        range.setEnd(node, end);
        return range.getBoundingClientRect().width;
      };
      const used = measure(first.firstChild, prefix.length);
      const fits = end => (end <= prefix.length ? measure(first.firstChild, end)
        : used + measure(second.firstChild, end - prefix.length)) <= width;
      let cut = middle;
      if (!fits(middle)) {
        // Search only at grapheme boundaries, then prefer a nearby
        // word break. Long unbroken file names take logarithmic reads.
        graphemes ??= new Intl.Segmenter();
        const offsets = Array.from(graphemes.segment(name.slice(0, middle)), part => part.index);
        let lo = 0, hi = offsets.length;
        while (lo + 1 < hi) {
          const mid = (lo + hi) >>> 1;
          if (fits(offsets[mid])) lo = mid;
          else hi = mid;
        }
        cut = offsets[lo];
        for (let i = lo; i > lo * .65; i--) {
          if (/[\s_-]/u.test(name[offsets[i]-1])) { cut = offsets[i]; break; }
        }
      }
      if (!cut || cut === prefix.length) continue;
      changes.push({label, first, second, middle, prefix:name.slice(0,cut), tail:name.slice(cut)});
    }
    for (const {label, first, second, middle, prefix, tail} of changes) {
      first.textContent = prefix;
      second.textContent = tail;
      if (prefix.length === middle) splits.delete(label);
      else splits.set(label, {middle, prefix, tail});
    }
  });
  // A folder can have thousands of entries. Subscribe to changes in
  // width only for the rows that are on screen.
  const visible = new win.IntersectionObserver(entries => {
    for (const {target, isIntersecting} of entries) {
      if (isIntersecting) observer.observe(target);
      else observer.unobserve(target);
    }
  });
  return {
    observe: label => visible.observe(label),
    disconnect() { visible.disconnect(); observer.disconnect(); },
  };
}

// Vertical trackpad deltas can be much smaller than a snap interval.
// Keep their fractional progress while the browser snaps the visible strip.
const stripWheels = new WeakMap();
function scrollSnappedStrip(strip, delta, time, pitch = 0) {
  const end = strip.scrollWidth - strip.clientWidth;
  const at = Math.abs(strip.scrollLeft);
  const wheel = stripWheels.get(strip);
  const recent = wheel && time - wheel.time < 180;
  // One mouse notch should reveal a whole lane, even if the browser
  // would snap a short step straight back. Queue against the destination
  // so rapid notches and reversals work before the first smooth frame.
  const step = pitch && Math.abs(delta) >= 48;
  const from = recent && (step && wheel.step || wheel.at === at) ? wheel.to : at;
  const amount = step ? Math.sign(delta) * pitch : delta;
  const to = Math.max(0, Math.min(end, from + amount));
  if (to === from) return from !== at;
  const smooth = step && !strip.ownerDocument.defaultView.matchMedia('(prefers-reduced-motion: reduce)').matches;
  strip.scrollTo({left:(strip.matches(':dir(rtl)') ? -1 : 1) * to, behavior:smooth ? 'smooth' : 'instant'});
  stripWheels.set(strip, {time, to, step, at:Math.abs(strip.scrollLeft)});
  return true;
}

// Keep a single strip of real commands, including their selection state and menus.
// Measure against the space without the arrows so widening a window always restores it.
function documentTools(surface, current) {
  const win = surface.ownerDocument.defaultView;
  const selector = '.document-tools > .w-toolbar';
  const slots = win.CSS.supports('width: calc(100% / attr(data-slots type(<number>)))');
  function update(strip, layout = false) {
    const head = strip.parentElement;
    const next = head.querySelector(':scope > .w-tool-page[data-step="1"]');
    if (!next) return;
    const prev = head.querySelector(':scope > .w-tool-page');
    if (layout) {
      const room = strip.clientWidth + prev.offsetWidth + next.offsetWidth;
      const touch = win.matchMedia('(pointer: coarse)').matches;
      const buttons = slots ? [...strip.querySelectorAll(':scope > button')] : [];
      const icons = buttons.length && buttons.every(b => b.matches('.w-btn.icon-only'));
      // Square icon buttons keep their height even when their columns widen.
      // Reserve one whole target per column, including after the arrows appear.
      const pitch = icons && Math.max(touch ? 44 : 30, ...buttons.map(b => b.offsetHeight));
      const overflow = icons ? pitch * buttons.length > room : strip.scrollWidth > room;
      const paged = overflow && room >= (touch ? 176 : 144);
      head.toggleAttribute('data-paged', paged);
      if (icons) {
        const count = Math.max(1, Math.floor(strip.clientWidth / pitch));
        if (Number(head.dataset.slots) !== count) head.dataset.slots = count;
      } else head.removeAttribute('data-slots');
    }
    const at = Math.abs(strip.scrollLeft);
    prev.toggleAttribute('disabled', at < 1);
    next.toggleAttribute('disabled', at >= strip.scrollWidth - strip.clientWidth - 1);
  }
  const observer = new win.ResizeObserver(entries => {
    // Observe the header. Showing the buttons changes the strip's own width.
    for (const {target} of entries) {
      const strip = target.querySelector(':scope > .w-toolbar');
      if (strip) update(strip, true);
    }
  });
  surface.addEventListener('scroll', event => {
    if (event.target.matches?.(selector)) update(event.target);
  }, true);
  // A second keypress can arrive before the first frame of smooth
  // scrolling. Continue from the requested stop until scrolling ends
  // or the person takes over the strip directly.
  const turning = new WeakMap();
  surface.addEventListener('scrollend', event => turning.delete(event.target), true);
  for (const type of ['pointerdown', 'wheel']) {
    surface.addEventListener(type, event => {
      const strip = event.target.closest?.(selector);
      if (strip) turning.delete(strip);
    }, {capture:true, passive:true});
  }
  // With fractional snap positions the browser can leave the next focused
  // tool just beyond the strip, behind a paging button. Reveal that edge
  // only on keyboard focus. Page Up/Down already choose their own stop.
  let paging = false, suspended;
  surface.addEventListener('focusout', ({target}) => {
    // Leaving the browser window blurs the tool without moving DOM focus.
    // Restoring that window must preserve a deliberate scroll.
    suspended = target === surface.ownerDocument.activeElement ? target : null;
  });
  surface.addEventListener('focusin', ({target, relatedTarget}) => {
    const restored = !relatedTarget && target === suspended;
    suspended = null;
    if (restored || paging || !target.matches?.('button:enabled:focus-visible')) return;
    const strip = target.parentElement;
    if (!strip?.matches(selector) || !strip.parentElement.hasAttribute('data-slots') ||
        !current() || !surface.ownerDocument.hasFocus() || target.closest('[inert],[hidden],[aria-disabled=true]')) return;
    const box = strip.getBoundingClientRect(), tool = target.getBoundingClientRect();
    if (!box.width || !tool.width || tool.width > box.width + 1) return;
    const delta = tool.left < box.left - 1 ? tool.left - box.left : Math.max(0, tool.right - box.right);
    if (Math.abs(delta) > 1) strip.scrollBy({left:delta * strip.offsetWidth / box.width, behavior:'instant'});
  });
  // Share the overlap across pages. A short last page otherwise repeats
  // almost the entire previous one, and Back lands on a different set.
  function turn(strip, step, focused) {
    const {slots, toolCount} = strip.parentElement.dataset;
    const direction = strip.matches(':dir(rtl)') ? -1 : 1;
    const behavior = win.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth';
    if (!slots) {
      if (focused) return false;
      strip.scrollBy({left:direction * step * Math.max(40, strip.clientWidth - 36), behavior});
      return true;
    }
    const last = toolCount - slots;
    const end = strip.scrollWidth - strip.clientWidth;
    if (last <= 0 || end <= 0) return false;
    const intervals = Math.ceil(last / slots);
    const pending = turning.get(strip);
    const current = pending?.end === end && pending.last === last
      ? pending.start : Math.round(Math.abs(strip.scrollLeft) * last / end);
    // A swipe can finish on any command. Find the next stop in that direction.
    let page = Math.round(current * intervals / last);
    let start = Math.round(page * last / intervals);
    if ((start - current) * step <= 0) {
      page += step;
      if (page < 0 || page > intervals) return false;
      start = Math.round(page * last / intervals);
    }
    if (focused) {
      const buttons = [...strip.querySelectorAll(':scope > button')];
      const column = buttons.indexOf(focused) - current;
      const visible = buttons.slice(start, start + Number(slots));
      let target, distance = Infinity;
      for (const [index, button] of visible.entries()) {
        const delta = Math.abs(index - column);
        if (delta < distance && button.matches(':enabled')) {
          target = button;
          distance = delta;
        }
      }
      if (!target) return false;
      paging = true;
      try { target.focus({preventScroll:true}); }
      finally { paging = false; }
    }
    const left = direction * start * end / last;
    if (behavior === 'smooth' && Math.abs(strip.scrollLeft - left) > 1) {
      turning.set(strip, {start, last, end});
    } else turning.delete(strip);
    strip.scrollTo({left, behavior});
    return true;
  }
  surface.addEventListener('click', event => {
    const page = event.target.closest?.('.w-tool-page');
    if (page) turn(page.parentElement.querySelector(':scope > .w-toolbar'), Number(page.dataset.step));
  });
  surface.addEventListener('keydown', event => {
    if (!event.target.matches?.('.w-toolbar > button')) return;
    const strip = event.target.closest(selector);
    if (strip) navigateStrip(event, strip, ':scope > button', false, false, turn);
  });
  return {
    refresh() {
      observer.disconnect();
      for (const strip of surface.querySelectorAll(selector)) observer.observe(strip.parentElement);
    },
    dispose() { observer.disconnect(); },
  };
}

// Compose a titleless navigation wrapper with the page it contains.
// Move the real controls before reconciliation, keeping keys and menus.
function composePageHeaders(root) {
  for (const bar of root.querySelectorAll('.w-window-bar:has(> .w-window-title + .w-row:last-child, > .w-row:first-child + .w-window-title:last-child)')) {
    const body = bar.parentElement?.querySelector(':scope > .w-window-body');
    // A window may reserve a row below its content for a save warning.
    // Only merge the page against the top edge, never a nested editor.
    const layer = body?.querySelector(':scope > .w-layer, :scope > .w-swapped > .w-layer > .w-layer');
    const shell = layer?.querySelector(':scope > .w-nav-shell, :scope > .w-col > .w-nav-shell:first-child');
    if (!shell) continue;
    if (!shell.matches('.has-sidebar, .has-overview')) {
      const docHead = shell.querySelector(':scope > .w-nav-columns > .w-nav-main > .w-nav-head');
      // A standalone detail such as a channel needs one title and
      // one menu. Keep navigation, tabs and compound toolbars intact.
      const title = docHead?.querySelector(':scope > .w-nav-head-lead:first-child > .w-nav-title:only-child');
      if (title && docHead.matches(':has(> .w-nav-head-lead + .w-nav-actions:last-child > .w-overflow-menu:only-child)')) {
        bar.classList.add('shares-detail');
        docHead.classList.add('shares-detail');
        if (bar.dataset.carries) title.parentElement.dataset.carries = bar.dataset.carries;
      }
      if (docHead?.querySelector(':scope > .w-nav-head-lead:empty + .w-toolbar')) {
        bar.classList.add('shares-document');
        docHead.classList.add('shares-document');
        // The merged bar covers just the controls. Let the free space
        // around the document tools carry the window too.
        if (bar.dataset.carries) docHead.dataset.carries = bar.dataset.carries;
      }
    }
    if (!shell.matches('.overview-only')) continue;
    const head = shell.querySelector(':scope > .w-nav-columns > .w-nav-overview > .w-nav-pane-head');
    if (head?.querySelector('.w-sidebar-toggle') && head.querySelector('.w-view-tabs')) {
      bar.classList.add('shares-overview');
      head.classList.add('shares-window');
      const title = head.querySelector(':scope > .w-nav-pane-title-wrap');
      if (bar.dataset.carries && title) title.dataset.carries = bar.dataset.carries;
    }
  }
  // Inline editors have the same paging, keyboard and touch behavior
  // as document headers. Keep the editor itself outside the strip.
  for (const commands of root.querySelectorAll('.w-page .w-toolbar:not(.vertical)')) {
    if (!commands.parentElement.querySelector(':scope > .w-prose-field')) continue;
    if (commands.querySelector(':scope > :not(button,.w-toolbar-sep,.w-menu-popup[data-menu-for])')) continue;
    const row = commands.ownerDocument.createElement('div');
    row.className = 'w-row w-prose-tools';
    commands.replaceWith(row);
    row.append(commands);
  }
  // A selection toolbar shares the header's paging and keyboard controls.
  // Keep its count and Clear button outside the scrollable strip.
  for (const header of root.querySelectorAll('.w-nav-head, .w-prose-tools, .w-row:has(> .w-toolbar[data-fill] > .w-toolbar-spacer:first-child)')) {
    const commands = header.querySelector(':scope > .w-toolbar');
    const selection = header.classList.contains('w-row');
    if (commands && !commands.querySelector(selection
        ? ':scope > :not(button,.w-toolbar-spacer:first-child,.w-toolbar-sep,.w-menu-popup[data-menu-for])'
        : ':scope > :not(button,.w-toolbar-sep,.w-menu-popup[data-menu-for])')) {
      header.classList.add('document-tools');
      header.dataset.toolCount = commands.querySelectorAll(':scope > button').length;
      for (const [step, label] of [[-1, 'Previous tools'], [1, 'Next tools']]) {
        const page = header.ownerDocument.createElement('button');
        page.type = 'button';
        page.className = 'w-btn plain icon-only w-tool-page';
        page.dataset.step = step;
        page.setAttribute('aria-label', label);
        if (step < 0) commands.before(page);
        else commands.after(page);
      }
    }
    if (selection) continue;
    // Prefer the toolbar shortcut (which can also navigate to the new
    // resource) over its generated command in this same header.
    const toolbar = header.querySelector(':scope > .w-nav-actions');
    const overflow = toolbar?.querySelector(':scope > .w-overflow-menu > .w-menu-popup');
    if (overflow) {
      const shortcuts = [...toolbar.querySelectorAll('button.icon-only[data-record][data-ev="press"][aria-label]:enabled')];
      for (const command of overflow.querySelectorAll(':scope > button.secondary[data-record][data-k*="~actions~action-"]')) {
        const name = command.querySelector(':scope > span')?.textContent;
        const icon = command.querySelector(':scope > svg');
        if (name && icon && shortcuts.some(b => b.dataset.record === command.dataset.record &&
          b.getAttribute('aria-label') === name && icon.isEqualNode(b.querySelector(':scope > svg')))) command.remove();
      }
      const first = overflow.querySelector(':scope > button[data-k*="~actions~action-"]');
      if (first?.matches(':not(.w-menu-sep) + button')) {
        const divider = root.ownerDocument.createElement('div');
        divider.className = 'w-menu-sep';
        divider.setAttribute('role','separator');
        first.before(divider);
      }
      if (!overflow.childElementCount) overflow.parentElement.remove();
    }
    const search = header.querySelectorAll(':scope > .w-nav-actions > button[data-a="search"]');
    const seen = new Set();
    for (const item of search) {
      const scope = [item.dataset.record, item.dataset.scope, item.title].join('\n');
      if (seen.has(scope)) item.remove();
      seen.add(scope);
    }
    if (!header.matches('.has-sidebar > .w-nav-columns > .w-nav-main > .w-nav-head')) continue;
    // A pinned list can already offer the leading toolbar command. Keep
    // the original button for drawers, collapsed panes and compact menus.
    const primary = toolbar?.querySelector(':scope > button.icon-only:first-child[data-record][data-ev="press"][aria-label]:enabled');
    if (primary) {
      const item = header.parentElement.parentElement.querySelector(
        ':scope > .w-nav-sidebar > .w-nav-pane-body > .w-docked > .w-docked-content > .w-nav-list > button.w-nav-item:first-child:enabled,' +
        ':scope > .w-nav-sidebar > .w-nav-pane-body > .w-nav-list > button.w-nav-item:first-child:enabled');
      const icon = item?.querySelector(':scope > svg');
      if (icon && item.parentElement.dataset.record === primary.dataset.record &&
          item.querySelector(':scope > .w-nav-item-label')?.textContent === primary.getAttribute('aria-label') &&
          icon.isEqualNode(primary.querySelector(':scope > svg'))) {
        primary.classList.add('w-sidebar-shortcut');
        if (primary.title && !item.title) item.title = primary.title;
      }
    }
    const inner = header.parentElement.querySelector(':scope > .w-nav-content > .w-nav-shell:not(.has-sidebar,.has-overview) > .w-nav-columns > .w-nav-main > .w-nav-head');
    const lead = inner?.querySelector(':scope > .w-nav-head-lead');
    const menu = inner?.querySelector(':scope > .w-nav-actions > .w-overflow-menu > .w-menu-popup');
    if (!lead || !menu || header.childElementCount !== 2) continue;
    const parent = header.querySelector(':scope > .w-nav-head-lead');
    const toggle = parent?.querySelector(':scope > .w-sidebar-toggle');
    const back = lead.querySelector(':scope > [data-a="back"]');
    const actions = toolbar?.querySelector(':scope > .w-overflow-menu > .w-menu-popup');
    if (!toggle || !actions) continue;
    // Keep workspace activity with its navigation. Each review needs its
    // own popover anchor, including when the detail has activity too.
    const activity = toolbar.querySelector(':scope > .w-catch-up');
    const places = header.parentElement.parentElement.querySelector(':scope > .w-nav-sidebar > .w-nav-pane-body');
    if (activity && !places) continue;
    // A pushed detail replaces the library title. Keep the drawer and
    // search reachable, and let the detail own the single action menu.
    if (back && !header.closest('.has-overview')) {
      if (parent.querySelector(':scope > :not(.w-sidebar-toggle,.w-nav-title)') ||
          toolbar.querySelector(':scope > :not(.w-overflow-menu,.w-catch-up,button[data-a="search"])')) continue;
      const title = lead.querySelector(':scope > .w-nav-title');
      const heading = inner.parentElement.querySelector(':scope > .w-nav-content .w-text.role-title');
      const destination = parent.querySelector(':scope > .w-nav-title')?.textContent;
      if (destination && title && heading?.textContent === title.textContent && back.querySelector('span')) {
        back.querySelector('span').textContent = destination;
        back.setAttribute('aria-label', destination);
        title.remove();
      } else {
        back.classList.add('icon-only');
        back.querySelector('span')?.remove();
      }
      if (!inner.querySelector('button[data-a="search"]')) {
        for (const button of search) menu.parentElement.before(button);
      }
    } else if (parent.childElementCount !== 1 || toolbar.childElementCount !== (activity ? 2 : 1)) continue;
    if (activity) places.before(activity);
    toggle.setAttribute('data-outer-nav','');
    lead.prepend(toggle);
    const divider = root.ownerDocument.createElement('div');
    divider.className = 'w-menu-sep';
    divider.setAttribute('role','separator');
    menu.append(divider, ...actions.childNodes);
    header.remove();
  }
}

// A transport can survive a page morph. Keep the audio element outside
// the tree and retain it only while the same control presents this song.
// Only the open package's own media is available through this bridge.
function packageAudio(surface, read, send, notify) {
  const win = surface.ownerDocument.defaultView;
  const tracks = new Map();
  function open(el) {
    const {k, medium} = el.dataset;
    const bytes = read(k);
    if (!bytes?.length) return null;
    const url = win.URL.createObjectURL(new win.Blob([bytes]));
    const audio = new win.Audio(url);
    let position, step = 0, failed = false, blocked = false, wasPlaying = false;
    const current = () => tracks.get(k)?.audio === audio;
    function fire(event, value) {
      if (current() && el.hasAttribute('data-' + event)) send({kind:'fire', key:k, event, value});
    }
    function report(force) {
      if (!(audio.duration > 0 && Number.isFinite(audio.duration))) return;
      const now = Math.floor(audio.currentTime / 5);
      if (!force && now === step) return;
      step = now;
      fire('progress', audio.currentTime / audio.duration);
    }
    // The media clock drives local motion. Keep resource updates at the
    // reporting cadence even when the browser paints at 120 Hz.
    const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
    let slider, elapsed, frame = null;
    function stop() {
      if (frame !== null) win.cancelAnimationFrame(frame);
      frame = null;
    }
    function tick() {
      frame = null;
      paint();
      animate();
    }
    function animate() {
      if (frame === null && slider && !failed && !audio.paused && !audio.ended &&
          audio.readyState >= audio.HAVE_FUTURE_DATA && !reduced.matches) {
        frame = win.requestAnimationFrame(tick);
      }
    }
    function paint() {
      if (!current() || !(audio.duration > 0)) return;
      if (!slider || slider.matches(':active')) return;
      slider.value = audio.currentTime / audio.duration;
      slider.style.setProperty('--w-pct', slider.value * 100 + '%');
      const seconds = Math.floor(audio.currentTime);
      if (elapsed === seconds) return;
      elapsed = seconds;
      const mins = Math.floor(seconds / 60);
      const pad = n => String(n).padStart(2,'0');
      slider.parentElement.firstElementChild.textContent =
        (mins >= 60 ? Math.floor(mins/60) + ':' + pad(mins%60) : mins) + ':' + pad(seconds%60);
    }
    function fail() {
      if (!current() || failed) return;
      failed = true;
      stop();
      fire('fail', ['This audio could not be played.', audio.currentTime]);
    }
    function play() {
      if (failed || !audio.paused || blocked) return;
      audio.play().catch(error => {
        if (!current() || error.name === 'AbortError') return;
        if (error.name === 'NotAllowedError') {
          blocked = true;
          notify('Press Play to start the audio.');
          if (el.dataset.playing === 'true') send({kind:'fire',key:k,event:'act_play_pause'});
        } else fail();
      });
    }
    audio.onloadedmetadata = () => {
      if (!current() || !Number.isFinite(audio.duration)) return;
      if (position > 0) audio.currentTime = Math.min(position, audio.duration);
      fire('length', audio.duration);
    };
    audio.onplaying = animate;
    audio.onwaiting = stop;
    audio.onpause = () => { if (audio.paused) stop(); };
    audio.ontimeupdate = () => { paint(); animate(); report(false); };
    audio.onended = () => { stop(); report(true); fire('ended'); };
    audio.onerror = fail;
    return {
      audio, medium,
      sync(node) {
        el = node;
        slider = node.querySelector('[data-slide="act_seek"]');
        elapsed = undefined;
        const next = Number(node.dataset.position);
        if (position !== next && audio.readyState && Math.abs(audio.currentTime - next) > .3) {
          audio.currentTime = next;
        }
        position = next;
        audio.volume = Math.max(0, Math.min(1, Number(node.dataset.volume)));
        const resume = !wasPlaying;
        wasPlaying = node.dataset.playing === 'true';
        if (wasPlaying) {
          if (resume || !audio.ended) play();
        } else {
          blocked = false;
          if (!audio.paused) { audio.pause(); report(true); }
        }
        paint();
        if (slider && !audio.paused) animate();
        else stop();
      },
      close() {
        stop();
        audio.onplaying = audio.onwaiting = audio.onpause = null;
        audio.onerror = audio.onended = audio.ontimeupdate = audio.onloadedmetadata = null;
        audio.pause();
        audio.removeAttribute('src');
        audio.load();
        win.URL.revokeObjectURL(url);
      },
    };
  }
  return {
    refresh() {
      const present = new Map(Array.from(surface.querySelectorAll('.w-media-transport[data-medium]'),
        el => [el.dataset.k, el]));
      for (const [key, track] of tracks) {
        if (track.medium !== present.get(key)?.dataset.medium) {
          tracks.delete(key);
          track.close();
        }
      }
      for (const [key, el] of present) {
        const track = tracks.get(key) ?? open(el);
        if (!track) continue;
        tracks.set(key, track);
        track.sync(el);
      }
    },
    dispose() {
      for (const track of tracks.values()) track.close();
      tracks.clear();
    },
  };
}

// Read the shell's declared edge inset before mounting. The visible
// shelf can be inset from the screen, but the pointer should reach the
// same shortcut at the last pixel without measuring on pointer moves.
function prepareDockEdges(root) {
  for (const body of root.querySelectorAll('.w-chrome-body:has(.w-magnify)')) {
    const edge = body.dataset.edge;
    const side = edge === 'leading' || edge === 'trailing';
    const band = side && body.parentElement?.matches('.w-layer > .w-col[data-at="center"]')
      ? body.parentElement.parentElement.parentElement : body.parentElement;
    const padding = side ? (edge === 'leading' ? 'paddingLeft' : 'paddingRight')
      : edge === 'top' ? 'paddingTop' : 'paddingBottom';
    if (body.hasAttribute('data-reserve') && band?.matches('.w-row,.w-col') && band.style[padding]) {
      body.style.setProperty('--edge-inset', band.style[padding]);
    }
    for (const tile of body.querySelectorAll('.w-magnify')) {
      if (tile.style.zoom) tile.style.setProperty('--edge-zoom', tile.style.zoom);
    }
  }
}

// List rows get a dedicated grip so scrolling and nested actions (such as
// Remove) remain independent. A dock tile is itself the handle.
function prepareRuns(root) {
  let desktopDocks;
  for (const run of root.querySelectorAll('.w-drag-run[data-reorder]')) {
    const vertical = run.hasAttribute('data-vertical');
    // Desktop grips move outside the scrolling strip in the editor.
    // Secondary shelves borrow the same sizing even when their grips
    // are hidden. Compact layouts keep their full touch targets.
    const lane = run.closest('.w-chrome-body.rounded .w-scroll');
    if (lane) {
      desktopDocks ??= !!root.querySelector('.w-chrome-body .w-drawing[data-drag-start]');
    }
    if (lane && desktopDocks) {
      const tiles = lane.querySelectorAll('.w-magnify.tiled:not([data-landing])');
      const scale = Number(tiles[0]?.style.zoom);
      if (tiles.length && scale) {
        const span = vertical ? 'var(--dock-height, 100vh)' : 'var(--dock-width, 100vw)';
        const gap = 4 * (tiles.length - 1);
        lane.style.setProperty('--dock-scale', scale);
        // Leave room for the frame, two grips and margins. The tile
        // decides how much padding to spend before the strip scrolls.
        lane.style.setProperty('--dock-room',
          `calc((${span} - ${60 + gap}px) / ${tiles.length * scale})`);
      }
    }
    const shortcuts = vertical ? 'Alt+ArrowUp Alt+ArrowDown' : 'Alt+ArrowLeft Alt+ArrowRight';
    for (const item of run.querySelectorAll(':scope > [data-run-item]')) {
      const tile = item.querySelector('.w-magnify > button');
      if (tile) {
        tile.setAttribute('aria-keyshortcuts',shortcuts);
      } else if (vertical) {
        const grip = item.ownerDocument.createElement('button');
        grip.type = 'button';
        grip.className = 'w-run-grip';
        grip.setAttribute('aria-label',item.dataset.title);
        grip.setAttribute('aria-keyshortcuts',shortcuts);
        item.prepend(grip);
      }
    }
  }
}

// Move the whole row, including the file preview, with the finger. The
// browser keeps vertical scrolling and pinch zoom. Only a horizontal
// contact takes capture, so a tap still reaches the original control.
function rowSwipes(surface, send) {
  const win = surface.ownerDocument.defaultView;
  const controller = new win.AbortController();
  const {signal} = controller;
  let drag, returning;
  function clear(item) {
    item.removeAttribute('data-swiping');
    item.removeAttribute('data-armed');
    item.removeAttribute('data-returning');
    item.style.removeProperty('--swipe-x');
    if (returning?.item === item) returning = null;
  }
  function reset() {
    if (drag) clear(drag.item);
    if (returning) clear(returning.item);
    drag = null;
  }
  surface.addEventListener('pointerdown', e => {
    if (e.pointerType !== 'touch') return;
    reset();
    if (!e.isPrimary || e.target.closest('a,input,select,textarea,button:not(.w-open-item),[contenteditable],[role=slider],[data-stop-prop]')) return;
    const item = e.target.closest('.w-list-item');
    if (!item?.querySelector(':scope > [data-swipe]') || !item.querySelector(':scope > .w-list-row')) return;
    drag = {item, id:e.pointerId, x:e.clientX, y:e.clientY};
  }, {signal});
  surface.addEventListener('pointermove', e => {
    if (drag?.id !== e.pointerId) return;
    const {item} = drag;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    if (!drag.action) {
      if (Math.hypot(dx,dy) < 16) return;
      if (Math.abs(dy) >= Math.abs(dx)) return reset();
      const leading = (dx > 0) !== item.matches(':dir(rtl)');
      const action = item.querySelector(leading ? ':scope > [data-swipe=leading]' : ':scope > [data-swipe=trailing]');
      if (!action) return reset();
      drag.width = item.getBoundingClientRect().width;
      if (!drag.width) return reset();
      drag.sign = Math.sign(dx);
      drag.action = action;
      surface.setPointerCapture(e.pointerId);
      item.dataset.swiping = dx > 0 ? 'right' : 'left';
    }
    const distance = Math.max(0, Math.min(1, dx * drag.sign / drag.width));
    item.style.setProperty('--swipe-x', (drag.sign * distance * 100) + '%');
    // Match SwipeRow's release distance. Never infer a destructive
    // command from speed, or from a second contact during a return.
    item.toggleAttribute('data-armed', distance >= .35);
  }, {signal});
  function finish(e) {
    if (e.type === 'lostpointercapture' && e.target !== surface) return;
    if (drag?.id !== e.pointerId) return;
    const {item, action, sign, x, width} = drag;
    drag = null;
    if (!action) return;
    const commit = e.type === 'pointerup' && item.hasAttribute('data-armed') &&
      (e.clientX - x) * sign >= width * .35 && surface.contains(item) && action.parentElement === item;
    item.setAttribute('data-returning','');
    item.style.setProperty('--swipe-x','0%');
    const face = item.querySelector(':scope > .w-list-row');
    const motion = face?.getAnimations().find(a => a.transitionProperty === 'translate');
    if (motion) {
      returning = {item, motion};
      const done = () => { if (returning?.motion === motion) clear(item); };
      motion.finished.then(done, done);
    } else clear(item);
    if (commit) send({kind:'fire', key:action.dataset.k, event:'swipe'});
  }
  for (const type of ['pointerup','pointercancel','lostpointercapture']) {
    surface.addEventListener(type, finish, {signal});
  }
  win.addEventListener('blur',reset,{signal});
  return {reset, dispose() { reset(); controller.abort(); }};
}

// Move cards by their live keys. The app decides how a placement changes
// the resource. Until then the source keeps its place, including on Escape.
function boardGestures(surface, send) {
  const doc = surface.ownerDocument, win = doc.defaultView;
  const controller = new win.AbortController();
  const on = (node,type,fn,capture = false) =>
    node.addEventListener(type,fn,{capture,signal:controller.signal});
  const movable = '.w-board-card[data-board-move]';
  const bodyOf = column => column.querySelector(':scope > .w-board-col-body');
  const cards = column => bodyOf(column).children;
  let held, frame, suppress;
  function clearMark() {
    const column = held?.column;
    if (!column) return;
    column.removeAttribute('data-receiving');
    column.style.removeProperty('--board-line');
    held.column = null;
  }
  function reset() {
    if (!held) return;
    win.cancelAnimationFrame(frame);
    frame = null;
    clearMark();
    const {board,card,id,ghost} = held;
    held = null;
    if (board.hasPointerCapture(id)) board.releasePointerCapture(id);
    ghost?.remove();
    board.removeAttribute('data-moving');
    card.removeAttribute('data-picked');
  }
  // Only the two affected lanes need layout. Find their visible rows by
  // layout position (still ordered even when painted mid-transition).
  function visible(lanes) {
    const rows = new Map();
    for (const lane of lanes) {
      if (!surface.contains(lane)) continue;
      const body = bodyOf(lane), items = body.children;
      const top = body.offsetTop + body.scrollTop, bottom = top + body.clientHeight;
      let lo = 0, hi = items.length;
      while (lo < hi) {
        const mid = (lo+hi) >>> 1;
        if (items[mid].offsetTop + items[mid].offsetHeight <= top) lo = mid+1;
        else hi = mid;
      }
      for (let i = lo; i < items.length && items[i].offsetTop < bottom; i++) {
        const item = items[i], key = item.dataset.row;
        if (key) rows.set(key, rows.has(key) ? null : item);
      }
      const foot = lane.querySelector(':scope > .w-board-col-foot');
      if (foot) rows.set(lane,foot);
    }
    return rows;
  }
  const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
  function placement(board, card, column, release) {
    if (reduced.matches) return;
    const lanes = new Set([card.closest('.w-board-col'),column]);
    const old = visible(lanes);
    const row = card.dataset.row;
    const from = new Map();
    for (const [key,item] of old) {
      if (item) from.set(key,item.getBoundingClientRect());
    }
    if (release && row && old.get(row) === card) from.set(row,release);
    for (const item of old.values()) cardMotions.get(item)?.cancel();
    for (const lane of lanes) cardMotions.get(bodyOf(lane))?.cancel();
    return () => {
      const scale = board.getBoundingClientRect().width / board.offsetWidth;
      if (!scale) return;
      const moves = [];
      const bodies = new Set();
      for (const [key,item] of visible(lanes)) {
        const start = from.get(key);
        if (!item || !start) continue;
        const end = item.getBoundingClientRect();
        // Account for a keyboard reveal that scrolled the whole board.
        const dx = key === row && release ? (start.left-end.left)/scale : 0;
        const dy = (start.top-end.top)/scale;
        const cross = key === row && !release && lanes.size > 1;
        if (key !== row && Math.abs(dx) < 1 && Math.abs(dy) < 1) continue;
        // Avoid flying across other columns or through a long scrolled list.
        const limit = cross ? 12 : 128;
        moves.push([item, Math.max(-48,Math.min(dx,48)), Math.max(-limit,Math.min(dy,limit)), cross, key === row]);
        if (item.matches('.w-board-card')) bodies.add(item.parentElement);
      }
      // A short lane shrinks immediately. Let its last card paint in
      // the vacated space without creating a transient scrollbar.
      const short = [...bodies].filter(body => body.scrollHeight <= body.clientHeight);
      for (const body of short) {
        playCardMotion(body, [{overflow:'visible'}, {overflow:'visible'}]);
      }
      for (const move of moves) settleCard(...move);
    };
  }
  function drop(board,card,column,before,release) {
    const target = before?.hasAttribute('data-board-drop') ? before : column;
    if (!target?.hasAttribute('data-board-drop') || !surface.contains(board) ||
        !board.contains(card) || !board.contains(target)) return;
    const row = card.dataset.row;
    const focused = doc.activeElement === card;
    const settle = placement(board,card,column,release);
    send({kind:'fire',event:'drop',board:board.dataset.k,key:target.dataset.k,
      source:card.dataset.k,slot:before?.dataset.k ?? ''});
    if (focused && row && surface.contains(board)) {
      const next = board.querySelector('.w-board-card[data-row="' + win.CSS.escape(row) + '"]');
      next?.focus({preventScroll:true});
      next?.scrollIntoView({block:'nearest',inline:'nearest'});
    }
    if (surface.contains(board)) settle?.();
  }
  function scrollEdge(node, point, low, high, horizontal, elapsed) {
    const inset = Math.min(40, (high-low)/3);
    const distance = Math.max(0,point-high+inset) - Math.max(0,low+inset-point);
    if (!distance || inset <= 0) return false;
    const offset = horizontal ? 'scrollLeft' : 'scrollTop';
    const was = node[offset];
    node[offset] += Math.sign(distance) * Math.ceil(Math.min(1, Math.abs(distance)/inset) * elapsed * .68);
    return node[offset] !== was;
  }
  function paint(now, ending = false) {
    frame = null;
    const {board,card,ghost,x,y,dx,dy,last} = held;
    const elapsed = Math.min(32, Math.max(1, now-last));
    held.last = now;
    const hit = doc.elementFromPoint(x,y);
    const column = hit?.closest('.w-board-col');
    const over = hit?.closest('.w-board') === board;
    const area = board.getBoundingClientRect();
    const scrolling = !ending && over && scrollEdge(board,x,area.left,area.right,true,elapsed);
    if (scrolling) frame = win.requestAnimationFrame(paint);
    ghost.style.translate = (x-dx)+'px '+(y-dy)+'px';
    if (!over || column?.parentElement !== board) return clearMark();
    const box = column.getBoundingClientRect();
    const body = bodyOf(column);
    const band = body.getBoundingClientRect();
    if (!ending && body.scrollHeight > body.clientHeight &&
        scrollEdge(body,y,band.top,band.bottom,false,elapsed)) frame ??= win.requestAnimationFrame(paint);
    // Search by midpoint even in a long, independently scrolled column.
    const children = body.children;
    let lo = 0, hi = children.length;
    while (lo < hi) {
      const mid = (lo+hi) >>> 1;
      const rect = children[mid].getBoundingClientRect();
      if (y < rect.top + rect.height/2) hi = mid;
      else lo = mid+1;
    }
    const before = children[lo];
    if (before === card || children[lo-1] === card ||
        !(column.hasAttribute('data-board-drop') || before?.hasAttribute('data-board-drop'))) return clearMark();
    const line = before ? before.getBoundingClientRect().top - 5
      : children.length ? children[lo-1].getBoundingClientRect().bottom + 4 : band.top + 2;
    // A pointer can spend many frames inside one slot. Avoid invalidating
    // the column and all its cards until the marker actually moves.
    const offset = Math.max(band.top,Math.min(line,band.bottom))-box.top;
    const entering = held.column !== column;
    if (entering) {
      clearMark();
      held.column = column;
      column.setAttribute('data-receiving','');
    }
    held.before = before;
    if (entering || held.offset !== offset) {
      column.style.setProperty('--board-line', offset+'px');
      held.offset = offset;
    }
  }
  on(surface,'pointerdown',event => {
    if (held || !event.isPrimary || event.button !== 0) return;
    suppress = null;
    const card = event.target.closest?.(movable);
    const board = card?.closest('.w-board');
    if (!board?.querySelector('[data-board-drop]') ||
        event.target.closest('button,input,textarea,select,a,[data-stop-prop],[contenteditable],.w-menu-popup') ||
        (event.pointerType === 'touch' && !event.target.closest('.w-board-handle'))) return;
    held = {board,card,id:event.pointerId,x:event.clientX,y:event.clientY};
  });
  on(win,'pointermove',event => {
    if (held?.id !== event.pointerId) return;
    const {card,board,id} = held;
    if (!held.ghost) {
      if (Math.hypot(event.clientX-held.x,event.clientY-held.y) < 6) return;
      if (!surface.contains(card)) return reset();
      const rect = card.getBoundingClientRect();
      held.dx = held.x - rect.left;
      held.dy = held.y - rect.top;
      held.last = win.performance.now();
      const ghost = held.ghost = card.cloneNode(true);
      ghost.inert = true;
      ghost.setAttribute('data-ghost','');
      ghost.setAttribute('aria-hidden','true');
      ghost.style.width = rect.width+'px';
      ghost.style.transformOrigin = held.dx+'px '+held.dy+'px';
      ghost.style.translate = rect.left+'px '+rect.top+'px';
      board.append(ghost);
      board.setPointerCapture(id);
      board.setAttribute('data-moving','');
      card.setAttribute('data-picked','');
      suppress = board;
    }
    held.x = event.clientX;
    held.y = event.clientY;
    frame ??= win.requestAnimationFrame(paint);
  },true);
  on(win,'pointerup',event => {
    if (held?.id !== event.pointerId) return;
    if (!held.ghost) return reset();
    held.x = event.clientX;
    held.y = event.clientY;
    win.cancelAnimationFrame(frame);
    paint(win.performance.now(),true);
    const {board,card,column,before,ghost} = held;
    const release = column && !reduced.matches && ghost.getBoundingClientRect();
    reset();
    if (column) drop(board,card,column,before,release);
  },true);
  on(surface,'click',event => {
    if (!event.detail || !suppress?.contains(event.target)) return;
    suppress = null;
    event.preventDefault();
    event.stopImmediatePropagation();
  },true);
  on(win,'pointercancel',e => { if (held?.id === e.pointerId) reset(); },true);
  on(surface,'lostpointercapture',e => { if (held?.board === e.target) reset(); });
  on(win,'blur',reset);
  on(win,'resize',reset);
  on(win,'keydown',e => {
    if (held && e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      reset();
    }
  },true);
  on(surface,'keydown',e => {
    const card = e.target;
    if (e.defaultPrevented || e.isComposing || e.shiftKey || e.metaKey || e.ctrlKey || held ||
        !['ArrowLeft','ArrowRight','ArrowUp','ArrowDown'].includes(e.key) ||
        !card.matches('.w-board-card[tabindex], .w-board-col-head')) return;
    const board = card.closest('.w-board'), column = card.closest('.w-board-col');
    if (!board || !column) return;
    const adjacent = () => {
      const index = Array.prototype.indexOf.call(board.children, column);
      const forward = (e.key === 'ArrowRight') !== board.matches(':dir(rtl)');
      return board.children[index + (forward ? 1 : -1)];
    };
    if (!e.altKey) {
      // Browse without firing a move. An empty lane still has a heading
      // to land on, so the next key can continue across the board.
      const across = e.key === 'ArrowLeft' || e.key === 'ArrowRight';
      const lane = across ? adjacent() : column;
      if (!lane?.matches('.w-board-col')) return;
      const index = Array.prototype.indexOf.call(cards(column), card);
      const rows = cards(lane);
      const row = across ? Math.min(Math.max(index, 0), rows.length-1) : index + (e.key === 'ArrowDown' ? 1 : -1);
      const target = rows[row] ?? (across ? lane.querySelector('.w-board-col-head') : null);
      if (!target) return;
      e.preventDefault();
      e.stopPropagation();
      if (!target.hasAttribute('tabindex')) target.tabIndex = -1;
      target.focus({preventScroll:true});
      const reveal = {block:'nearest', inline:'nearest', container:'nearest', behavior:reduced.matches ? 'instant' : 'smooth'};
      if (across) lane.scrollIntoView(reveal);
      if (target !== lane.firstElementChild) target.scrollIntoView(reveal);
      return;
    }
    if (!card.matches(movable)) return;
    if (!board.querySelector('[data-board-drop]')) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      const rows = cards(column);
      const index = Array.prototype.indexOf.call(rows,card);
      const step = e.key === 'ArrowUp' ? -1 : 1;
      if (rows[index+step]) drop(board,card,column,rows[step < 0 ? index-1 : index+2]);
    } else {
      const next = adjacent();
      if (next?.matches('.w-board-col')) drop(board,card,next,null);
    }
  },true);
  return {reset,dispose() { reset(); controller.abort(); }};
}

function runGestures(surface, send, restDock) {
  const win = surface.ownerDocument.defaultView;
  const controller = new win.AbortController();
  const on = (node,type,fn,capture = false) =>
    node.addEventListener(type,fn,{capture,signal:controller.signal});
  const itemSelector = '.w-drag-run[data-reorder] > [data-run-item]';
  const rows = run => [...run.querySelectorAll(':scope > [data-run-item]')];
  const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
  // The same resource can appear in the editor and the dock. Settle
  // surviving views from their visible positions after one synchronous edit.
  let dropping = false;
  function finish(run, item, slot) {
    const before = reduced.matches ? [] : Array.from(surface.querySelectorAll(itemSelector),
      node => [node,node.getBoundingClientRect()]);
    reset();
    if (item !== slot) {
      dropping = true;
      try {
        send({kind:'fire', event:'drop', key:run.dataset.k, source:item.dataset.k, slot:slot.dataset.k});
      } finally {
        dropping = false;
      }
    }
    const moves = [];
    for (const [node,box] of before) {
      if (!surface.contains(node)) continue;
      const next = node.getBoundingClientRect();
      const dx = box.left-next.left, dy = box.top-next.top;
      if (Math.abs(dx)+Math.abs(dy) > .5) moves.push([node,dx,dy]);
    }
    for (const [node,dx,dy] of moves) {
      node.animate([{translate:dx+'px '+dy+'px'},{translate:'0 0'}],
        {id:'run-settle',duration:180,easing:'cubic-bezier(.2,.8,.25,1)'});
    }
  }
  let held, frame, suppress;
  function reset() {
    win.cancelAnimationFrame(frame);
    frame = null;
    const drag = held;
    held = null;
    if (!drag?.items) return;
    for (const view of drag.views) {
      view.run.removeAttribute('data-sorting');
      view.items[drag.from].removeAttribute('data-lifted');
      for (const node of view.items) node.style.removeProperty('translate');
    }
    if (drag.run.hasPointerCapture(drag.id)) drag.run.releasePointerCapture(drag.id);
  }
  function measure(run, items, from) {
    for (const node of items) {
      for (const motion of node.getAnimations()) if (motion.id === 'run-settle') motion.cancel();
    }
    const vertical = run.hasAttribute('data-vertical');
    const start = vertical ? 'top' : 'left', size = vertical ? 'height' : 'width';
    const boxes = items.map(node => node.getBoundingClientRect());
    const centres = boxes.map(b => b[start] + b[size]/2);
    const sign = centres[0] > centres.at(-1) ? -1 : 1;
    const gap = parseFloat(win.getComputedStyle(run)[vertical ? 'rowGap' : 'columnGap']) || 0;
    const shift = n => vertical ? '0 '+n+'px' : n+'px 0';
    return {run,items,centres,sign,step:boxes[from][size]+gap,shift};
  }
  function begin() {
    const {run,item,id,vertical} = held;
    restDock();
    const items = rows(run);
    const from = items.indexOf(item);
    if (from < 0 || items.length < 2) return reset();
    // The inspector may show another dock with the same app names.
    // Only preview a run that presents the same ordered resources.
    const views = [measure(run,items,from)];
    for (const other of surface.querySelectorAll('.w-drag-run[data-reorder]')) {
      if (other === run) continue;
      const peers = rows(other);
      if (peers.length === items.length && peers.every((node,i) =>
        node.dataset.runItem && node.dataset.runItem === items[i].dataset.runItem)) {
        views.push(measure(other,peers,from));
      }
    }
    const lane = run.closest('.w-scroll, .w-panel-body, .w-nav-content');
    const scroll = vertical ? 'scrollTop' : 'scrollLeft';
    const viewport = lane?.getBoundingClientRect();
    // The lifted row must never increase the distance we can scroll.
    const range = !lane ? 0 : vertical ? lane.scrollHeight-lane.clientHeight : lane.scrollWidth-lane.clientWidth;
    const reverse = !vertical && lane?.matches(':dir(rtl)');
    Object.assign(held,{items,views,from,to:from,
      lane,scroll,initial:lane?.[scroll] ?? 0,viewport,min:reverse ? -range : 0,max:reverse ? 0 : range});
    suppress = run;
    run.setPointerCapture(id);
    for (const view of views) {
      view.run.setAttribute('data-sorting','');
      view.items[from].setAttribute('data-lifted','');
    }
  }
  function paint(now) {
    frame = null;
    const {vertical,items,item,views,from,point,origin,lane,scroll,viewport} = held;
    const {sign,centres,shift} = views[0];
    if (lane) {
      const distance = Math.max(0,point-viewport[vertical?'bottom':'right']+30) -
        Math.max(0,viewport[vertical?'top':'left']+30-point);
      const before = lane[scroll];
      const dt = Math.max(0,Math.min(32,now-(held.time ?? now-16)));
      held.time = now;
      // Follow the fractional destination across frames. At the slow edge
      // of the zone a single frame can move less than one device pixel.
      const limit = distance > 0 ? held.max : held.min;
      if (distance && (limit-before)*distance > 0) {
        const step = Math.max(-1,Math.min(1,distance/30))*dt*.55;
        const dest = Math.max(held.min,Math.min(held.max,before + step + (held.remainder ?? 0)));
        lane[scroll] = dest;
        const remainder = dest-lane[scroll];
        held.remainder = Math.abs(remainder) < 1 ? remainder : 0;
        if (dest !== limit && (lane[scroll] !== before || Math.abs(remainder) < 1)) {
          frame = win.requestAnimationFrame(paint);
        }
      } else {
        held.remainder = 0;
      }
    }
    const delta = point-origin + (lane ? lane[scroll]-held.initial : 0);
    const centre = Math.max(Math.min(centres[0],centres.at(-1)),
      Math.min(Math.max(centres[0],centres.at(-1)),centres[from]+delta));
    let to = held.to;
    while (to+1 < items.length && sign*(2*centre-centres[to]-centres[to+1]) > 0) to++;
    while (to > 0 && sign*(2*centre-centres[to]-centres[to-1]) < 0) to--;
    if (to !== held.to) {
      for (const view of views) {
        for (let i=Math.min(from,to,held.to); i<=Math.max(from,to,held.to); i++) {
          if (i === from) continue;
          const displaced = i >= Math.min(from,to) && i <= Math.max(from,to);
          const offset = displaced ? Math.sign(from-to)*view.sign*view.step : 0;
          view.items[i].style.translate = view.shift(offset);
        }
        if (view !== views[0]) {
          view.items[from].style.translate = view.shift(view.centres[to]-view.centres[from]);
        }
      }
      held.to = to;
    }
    item.style.translate = shift(centre-centres[from]);
  }
  on(surface,'pointerdown',e => {
    if (held || !e.isPrimary || e.button !== 0) return;
    suppress = null;
    const item = e.target.closest?.(itemSelector);
    if (!item) return;
    const run = item.parentElement;
    const vertical = run.hasAttribute('data-vertical');
    if (e.target.closest('input,textarea,select,a,[contenteditable]')) return;
    if (e.target.closest('button') && !e.target.closest('.w-run-grip,.w-magnify')) return;
    if (e.pointerType === 'touch' && !e.target.closest('.w-run-grip')) {
      const lane = run.closest('.w-scroll');
      if (!e.target.closest('.w-magnify') || (lane && !lane.hasAttribute('data-touch-sort'))) return;
    }
    held = {item,run,vertical,id:e.pointerId,origin:vertical ? e.clientY : e.clientX};
  });
  on(win,'pointermove',e => {
    if (held?.id !== e.pointerId) return;
    const point = held.vertical ? e.clientY : e.clientX;
    if (!held.items) {
      if (Math.abs(point-held.origin) < 6) return;
      begin();
      if (!held) return;
    }
    held.point = point;
    frame ??= win.requestAnimationFrame(paint);
  },true);
  on(win,'pointerup',e => {
    if (held?.id !== e.pointerId) return;
    if (!held.items) return reset();
    held.point = held.vertical ? e.clientY : e.clientX;
    win.cancelAnimationFrame(frame);
    paint(win.performance.now());
    const {run,item,items,to} = held;
    finish(run,item,items[to]);
  },true);
  on(surface,'click',e => {
    if (suppress && e.detail) {
      suppress = null;
      e.preventDefault();
      e.stopImmediatePropagation();
    }
  },true);
  on(win,'pointercancel',e => { if (held?.id === e.pointerId) reset(); },true);
  // A touch initially belongs to the pressed grip. Transferring it to the
  // run releases that implicit capture before the run receives pointerup.
  on(surface,'lostpointercapture',e => {
    if (held?.id === e.pointerId && e.target === held.run) reset();
  });
  on(win,'blur',reset);
  on(win,'resize',reset);
  on(win,'keydown',e => {
    if (held && e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (held.items) finish(held.run,held.item,held.item);
      else reset();
    }
  },true);
  on(surface,'keydown',e => {
    if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || held ||
      !e.target.matches('.w-run-grip,.w-magnify > button')) return;
    const item = e.target.closest(itemSelector);
    if (!item) return;
    const run = item.parentElement;
    const vertical = run.hasAttribute('data-vertical');
    const direction = vertical ? {ArrowUp:-1,ArrowDown:1} : {ArrowLeft:-1,ArrowRight:1};
    if (!Object.hasOwn(direction,e.key)) return;
    e.preventDefault();
    const items = rows(run);
    const step = !vertical && run.matches(':dir(rtl)') ? -1 : 1;
    const index = items.indexOf(item)+direction[e.key]*step;
    if (!items[index]) return;
    restDock();
    finish(run,item,items[index]);
    rows(run)[index]?.querySelector('.w-run-grip,.w-magnify > button')?.focus();
  });
  return {reset, get dropping() { return dropping; }, dispose() { reset(); controller.abort(); }};
}

// Panes mounted by the same workspace client share one drag. Only an opaque
// nonce enters DataTransfer. The bridge resolves both nodes from live pages.
const resourceDrags = new WeakMap();
function resourceDrops(surface, send, pane, handle) {
  const win = surface.ownerDocument.defaultView;
  const controller = new win.AbortController();
  const on = (type, listener) => surface.addEventListener(type, listener, {signal:controller.signal});
  const format = 'application/x-tilo-local-drag';
  const {client, workspace, viewer} = pane ?? {};
  const scope = client ?? surface;
  function highlight(drag, target) {
    if (!drag || (target === drag.over && target?.dataset.k === drag.overKey)) return;
    drag.over?.removeAttribute('data-over');
    drag.over = target;
    drag.overKey = target?.dataset.k;
    target?.setAttribute('data-over', '');
  }
  function clear() {
    const drag = resourceDrags.get(scope);
    highlight(drag, null);
    drag?.source.removeAttribute('data-dragging');
    resourceDrags.delete(scope);
  }
  function destination(event, drag) {
    if (!drag || !drag.surface.contains(drag.source) || !drag.source.isConnected ||
        drag.source.dataset.k !== drag.key || drag.source.dataset.resource !== drag.id ||
        !event.dataTransfer?.types.includes(format)) return;
    if (drag.surface !== surface && (!workspace || !viewer || workspace !== drag.workspace ||
        viewer !== drag.viewer || workspace !== client.workspace || viewer !== client.peer?.userPublicKey)) return;
    const target = event.target.closest?.('.w-drop-target[data-drop-ev="drop"][data-k]:not([data-guide-for])');
    if (target && surface.contains(target) && !drag.source.contains(target)) return target;
  }
  on('dragstart', event => {
    clear();
    const source = event.target;
    if (event.defaultPrevented || !event.dataTransfer ||
        !source.matches?.('.w-drag-source[data-resource][data-k]:not([data-edge-handle])')) return;
    const token = win.crypto.getRandomValues(new Uint32Array(4)).join('-');
    event.dataTransfer.setData(format, token);
    event.dataTransfer.effectAllowed = 'copy';
    source.setAttribute('data-dragging', '');
    resourceDrags.set(scope, {surface, handle, workspace, viewer, source,
      key:source.dataset.k, id:source.dataset.resource, token});
  });
  on('dragover', event => {
    const drag = resourceDrags.get(scope);
    const target = destination(event, drag);
    highlight(drag, target);
    if (!target) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'copy';
  });
  on('dragleave', event => {
    const drag = resourceDrags.get(scope);
    if (drag?.over && surface.contains(drag.over) && !drag.over.contains(event.relatedTarget)) highlight(drag, null);
  });
  on('drop', event => {
    const drag = resourceDrags.get(scope);
    const target = destination(event, drag);
    const current = target && target === drag.over && target.dataset.k === drag.overKey;
    clear();
    if (!current || event.dataTransfer.getData(format) !== drag.token) return;
    event.preventDefault();
    const box = target.getBoundingClientRect();
    send({kind:'fire', event:'drop', key:target.dataset.k, source:drag.key,
      ...(drag.surface === surface ? {} : {sourceHandle:drag.handle}),
      value:[Math.floor(event.clientX-box.left), Math.floor(event.clientY-box.top)]});
  });
  on('dragend', clear);
  return () => {
    const drag = resourceDrags.get(scope);
    if (drag?.surface === surface || (drag?.over && surface.contains(drag.over))) clear();
    controller.abort();
  };
}

// Edge guides are behind the workspace. Hit-test their resting rectangles
// during capture, never the controls or windows painted above them.
function edgeGestures(surface, send) {
  const doc = surface.ownerDocument, win = doc.defaultView;
  const controller = new win.AbortController();
  const on = (node, name, fn, capture = false) =>
    node.addEventListener(name, fn, {capture, signal:controller.signal});
  const ghost = doc.createElement('div');
  ghost.className = 'w-edge-ghost';
  ghost.setAttribute('aria-hidden', 'true');
  const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
  let positions = new Map();
  let held, frame, swallow = false;
  // A centred inspector can cover the selected dock on a short display.
  // Use the resting rows, since the chrome itself animates in from outside.
  let inspector, layer, rows;
  function fitInspector() {
    if (!inspector) return;
    const bounds = layer.getBoundingClientRect();
    let top = bounds.top, bottom = bounds.bottom;
    for (const {row, edge} of rows) {
      const box = row.getBoundingClientRect();
      if ((row.dataset.barPreview || edge) === 'top') top = Math.max(top, box.bottom);
      else bottom = Math.min(bottom, box.top);
    }
    // Leave a visible gap around the panel without sacrificing the last
    // usable row of controls on very short displays.
    const gap = Math.min(8, Math.max(0, (bottom - top - 172) / 2));
    if (top > bounds.top) top += gap;
    if (bottom < bounds.bottom) bottom -= gap;
    const room = Math.min(bounds.height, Math.max(172, bottom - top));
    const half = Math.min(room, inspector.offsetHeight) / 2;
    const centre = bounds.top + bounds.height / 2;
    const y = bottom - top < room ? centre : Math.max(top + half, Math.min(centre, bottom - half));
    inspector.style.setProperty('--editor-room', room + 'px');
    inspector.style.setProperty('--editor-offset', (y - centre) + 'px');
  }
  const layout = new win.ResizeObserver(fitInspector);
  function observeInspector(lane) {
    layout.disconnect();
    layer = lane?.closest('.w-layer');
    inspector = layer?.querySelector(':scope > :is([data-at="leading"],[data-at="center"],[data-at="trailing"]) .w-panel[data-sized]');
    if (!layer) { rows = null; return; }
    // The style cards render real chrome at miniature scale. Measuring
    // them as screen edges would feed the panel's size back into itself.
    rows = [...layer.querySelectorAll('.w-chrome-body:is([data-edge="top"],[data-edge="bottom"])')]
      .filter(body => !inspector?.contains(body))
      .map(body => ({body, row:body.parentElement, edge:body.dataset.edge}));
    if (!inspector) return;
    layout.observe(layer);
    layout.observe(inspector);
    for (const {row} of rows) layout.observe(row);
  }
  // The compact inspector carries the grip separately. The only edge
  // omitted from a dock's three legal destinations is its current one.
  function dockFor(drag) {
    const body = drag.source.closest('.w-chrome-body');
    if (body) return body.querySelector('.w-magnify') ? body : null;
    const edges = new Set(drag.targets.map(t => t.edge));
    if (edges.size !== 3 || edges.has(undefined)) return null;
    return drag.docks.find(dock => !edges.has(dock.dataset.edge));
  }
  function clearPreview(drag) {
    drag.over?.lane.removeAttribute('data-previewing');
    for (const {body, preview} of drag.previews) {
      body.removeAttribute('data-placing');
      preview.remove();
    }
    if (drag.barRows) {
      for (const row of drag.barRows) {
        row.removeAttribute('data-bar-preview');
        row.removeAttribute('data-bar-neighbour');
        row.style.removeProperty('--preview-shift');
      }
      drag.barRows = null;
      fitInspector();
    }
    drag.previews.length = 0;
    ghost.hidden = false;
  }
  function artwork(button, size, badges) {
    const tile = button.parentElement;
    const icon = doc.createElement('span');
    icon.className = tile.classList.contains('tiled') ? 'w-icon app-tile' : 'w-icon';
    icon.style.setProperty('--tile-size', size + 'px');
    for (const name of ['--tile-0','--tile-1','--tile-2']) {
      icon.style.setProperty(name, tile.style.getPropertyValue(name));
    }
    const parts = badges ? '.tile-mark,.tilo-glyph,.w-badge,.w-dot' : '.tile-mark,.tilo-glyph';
    for (const mark of button.querySelectorAll(':scope > :is(' + parts + ')')) {
      icon.append(mark.cloneNode(true));
    }
    return icon;
  }
  // Only carry the shell's passive artwork. Cloning a live dock would
  // duplicate command keys, drop targets and application previews.
  // Secondary docks take their name from Edge.label(). Reuse the editor's
  // localized edge choices when shown, including during a two-dock swap.
  function edgeChoice(body, edge, title) {
    const key = at => at === 'leading' ? 'left' : at === 'trailing' ? 'right' : at;
    for (const group of inspector?.querySelectorAll('.w-toggle-group') || []) {
      const option = at => group.querySelector('.w-seg[data-k$="/' + key(at) + '"] > span');
      if (option(body.dataset.edge)?.textContent === title) {
        return option(edge);
      }
    }
  }
  function shelfHandle(source, edge) {
    const glyph = source?.querySelector('.w-icon > .tilo-glyph');
    if (!glyph) return null;
    const handle = doc.createElement('span');
    handle.className = 'w-edge-grip';
    handle.style.width = source.offsetWidth + 'px';
    handle.style.height = source.offsetHeight + 'px';
    handle.append(glyph.cloneNode(true));
    const label = source.querySelector('.w-text');
    const body = source.closest('.w-chrome-body');
    const title = body.getAttribute('aria-label');
    if (label && title) {
      const name = doc.createElement('span');
      name.className = label.className;
      const choice = source.dataset.title !== title && edgeChoice(body, edge, source.dataset.title);
      name.textContent = choice?.textContent || title;
      if (choice?.offsetWidth) {
        // The segment and the handle can use different type sizes. Budget
        // for the segment, but let the handle fit the label at its own size.
        handle.style.minWidth = 'max-content';
        handle.style.boxSizing = 'border-box';
        handle.style.paddingInline = win.getComputedStyle(label.parentElement).paddingInline;
        handle.style.width = source.offsetWidth - label.offsetWidth + choice.offsetWidth + 'px';
      }
      handle.append(name);
    }
    return handle;
  }
  // Move only the drawing, never its interactive wrapper. Both resize
  // grips and running indicators turn with the destination edge.
  function previewDrawing(drawing, turn) {
    const graphic = drawing.cloneNode(true);
    graphic.removeAttribute('class');
    const {width, height} = drawing.viewBox.baseVal;
    graphic.style.width = width + 'px';
    graphic.style.height = height + 'px';
    if (turn) graphic.style.rotate = '90deg';
    return graphic;
  }
  function previewMark(tile, side) {
    const drawing = tile.parentElement.querySelector(':scope > .w-magnify + [data-at] .w-drawing[data-reading] > svg');
    if (!drawing) return null;
    const mark = doc.createElement('span');
    mark.className = 'w-edge-mark';
    mark.append(previewDrawing(drawing, side !== tile.classList.contains('vertical')));
    return mark;
  }
  function previewAt(body, edge) {
    const side = edge === 'leading' || edge === 'trailing';
    const bounds = held.bounds;
    // Lay horizontal shelves out first. When two docks trade places,
    // the vertical one should be centred in the remaining work area.
    let top = edge === 'bottom' ? bounds.top : held.belowBar;
    let bottom = bounds.bottom;
    if (side) {
      for (const {row, edge} of rows || []) {
        if (row.contains(held.dock)) continue;
        const box = row.getBoundingClientRect();
        if (edge === 'top') top = Math.max(top, box.bottom);
        else bottom = Math.min(bottom, box.top);
      }
      for (const {preview, depth} of held.previews) {
        if (preview.dataset.edge === 'top') top += depth;
        if (preview.dataset.edge === 'bottom') bottom -= depth;
      }
    }
    const span = side ? bottom - top : bounds.width;
    if (span <= 0) return;
    const preview = doc.createElement('div');
    preview.className = 'w-edge-preview';
    preview.inert = true;
    preview.setAttribute('aria-hidden','true');
    preview.dataset.edge = edge;
    const floating = body.classList.contains('rounded');
    preview.classList.toggle('rounded', floating);
    preview.toggleAttribute('data-glass', body.hasAttribute('data-glass'));
    const source = body.querySelector('[data-edge-handle]');
    const handle = floating && shelfHandle(source, edge);
    const primary = source && source.dataset.title === body.getAttribute('aria-label');
    const inset = floating ? (side && primary ? 6 : 10) : 0;
    preview.style[side ? 'top' : 'left'] = (side ? top : bounds.left) + span / 2 + 'px';
    preview.style[side ? 'maxHeight' : 'maxWidth'] = Math.max(0, span - inset * 2) + 'px';
    if (!floating) preview.style[side ? 'height' : 'width'] = span + 'px';
    const start = edge === 'leading' || edge === 'top';
    const origin = side ? bounds.left : top;
    const end = side ? bounds.right : bounds.bottom;
    preview.style[side ? 'left' : 'top'] = (start ? origin + inset : end - inset) + 'px';
    // Carry only passive artwork, never a second actionable toolbar or
    // a copy of a window's content. Bound the work by the visible strip.
    const buttons = body.querySelectorAll('.w-magnify > button');
    if (!buttons.length) return;
    // Fit the destination, including the frame and both margins. A
    // scrolling run ends with a count instead of a clipped last icon.
    const first = buttons[0].parentElement;
    const scale = Number(first.style.zoom) || 1;
    const slot = first.offsetWidth * scale;
    const spacing = parseFloat(win.getComputedStyle(first.closest('.w-drag-run') || first).gap);
    const gap = Number.isFinite(spacing) ? spacing : 4;
    const grip = body.querySelector('.w-drawing[data-drag-start]');
    const wasSide = ['leading','trailing'].includes(body.dataset.edge);
    const gripSize = grip ? (wasSide ? grip.offsetHeight : grip.offsetWidth) : 0;
    const available = Math.floor(span - 2 * inset - 14);
    const handleSize = handle ? parseFloat(side ? handle.style.height : handle.style.width) : 0;
    const ends = (handleSize ? handleSize + 8 : 0) + (gripSize ? gripSize + 8 : 0);
    // A short edge spends the edit handles before shrinking the artwork.
    const tools = ends && available - ends >= Math.min(buttons.length, 3) * 30;
    const room = available - (tools ? ends : 0);
    const pitch = 24 + gap;
    const overflow = buttons.length * pitch > room + gap;
    const counter = overflow ? 18 + 8 * String(buttons.length).length : 0;
    const count = overflow ? Math.max(0, Math.floor((room - counter) / pitch)) : buttons.length;
    if (room < counter) return;
    const limit = (room - counter + (overflow ? 0 : gap)) / Math.max(1, count) - gap;
    if (tools && handle) preview.append(handle);
    const run = doc.createElement('span');
    run.className = 'w-edge-run';
    run.style.gap = gap + 'px';
    preview.append(run);
    for (let i = 0; i < count; i++) {
      const button = buttons[i];
      const tile = button.parentElement;
      const zoom = Number(tile.style.zoom) || 1;
      const size = button.offsetWidth * zoom;
      if (!size) continue;
      const step = Math.min(limit, tile.offsetWidth * zoom || size);
      const cell = doc.createElement('span');
      cell.className = 'w-edge-cell';
      cell.style.setProperty('--pitch', step + 'px');
      const face = Math.min(size, Math.max(24, step - (tile.offsetWidth - button.offsetWidth) * zoom));
      const icon = artwork(button, button.offsetWidth, true);
      icon.style.zoom = face / button.offsetWidth;
      cell.append(icon);
      const mark = previewMark(tile, side);
      if (mark) cell.append(mark);
      run.append(cell);
    }
    if (tools && gripSize && !overflow) {
      const end = doc.createElement('span');
      end.className = 'w-edge-resize';
      end.style.flexBasis = gripSize + 'px';
      const drawing = grip.querySelector(':scope > svg[viewBox]');
      if (drawing) end.append(previewDrawing(drawing, side !== wasSide));
      else end.style.setProperty('--length', Math.min(36, slot * .6) + 'px');
      preview.append(end);
    }
    if (overflow) {
      const more = doc.createElement('span');
      more.className = 'w-edge-more';
      more.textContent = '+' + (buttons.length - count);
      run.append(more);
    }
    if (!run.childElementCount) return;
    const depth = 2 * inset + 14 + Math.max(tools && handle ? source.offsetHeight : 0,
      Math.min(slot, limit)) + 8;
    held.previews.push({body,preview,depth});
  }
  // Move the existing menu row so the preview keeps the current window's
  // commands, clock and status. Its layout slot and capture stay in place.
  function previewBar(next) {
    // The inspector also carries the handle on small screens. Only the
    // menu bar has a single permitted destination.
    if (held.targets.length !== 1 || !['top','bottom'].includes(next.edge)) return;
    const bar = held.source.closest('.w-chrome-body');
    const current = rows.find(({body}) => (!bar || bar === body) &&
      !body.matches('[data-reserve], :has(.w-magnify)'));
    if (!current || current.edge === next.edge) return;
    const box = current.row.getBoundingClientRect();
    const toTop = next.edge === 'top';
    let bottom = held.bounds.bottom;
    const moving = [];
    for (const {row, edge} of rows) {
      if (row === current.row) continue;
      if (edge === 'bottom') bottom = Math.min(bottom, row.getBoundingClientRect().top);
      else moving.push(row);
    }
    if (bottom - held.bounds.top < box.height) return;
    held.barRows = [current.row, ...moving];
    const y = toTop ? held.bounds.top : bottom - box.height;
    current.row.style.setProperty('--preview-shift', (y - box.top) + 'px');
    current.row.setAttribute('data-bar-preview', next.edge);
    for (const row of moving) {
      row.style.setProperty('--preview-shift', (toTop ? box.height : -box.height) + 'px');
      row.setAttribute('data-bar-neighbour','');
    }
    ghost.hidden = true;
    next.lane.setAttribute('data-previewing','');
    fitInspector();
  }
  function previewDrop(next) {
    clearPreview(held);
    held.over = next;
    if (!next?.edge) return;
    if (!held.dock) return previewBar(next);
    const other = held.docks.find(body => body.dataset.edge === next.edge);
    const from = held.dock.dataset.edge;
    if (other && (from === 'top' || from === 'bottom')) {
      previewAt(other, from);
      previewAt(held.dock, next.edge);
      held.previews.reverse();
    } else {
      previewAt(held.dock, next.edge);
      if (other) previewAt(other, from);
    }
    if (!held.previews.length) return;
    ghost.hidden = true;
    next.lane.setAttribute('data-previewing','');
    for (const {body,preview} of held.previews) {
      // Keep a faint origin on a free move, but never show two
      // overlapping shelves when another dock takes its place.
      const replaced = held.previews.some(p => p.preview.dataset.edge === body.dataset.edge);
      body.setAttribute('data-placing', replaced ? 'swap' : 'move');
      surface.parentElement.append(preview);
    }
  }
  function reset() {
    win.cancelAnimationFrame(frame);
    frame = null;
    const drag = held;
    held = null;
    if (!drag) return;
    clearPreview(drag);
    ghost.remove();
    drag.source.removeAttribute('data-moving');
    for (const {lane} of drag.targets) {
      lane.removeAttribute('data-available');
      lane.removeAttribute('data-over');
    }
    if (drag.source.hasPointerCapture(drag.id)) drag.source.releasePointerCapture(drag.id);
  }
  function locate(x, y) {
    // Match native DropTarget. Two guide rectangles share each corner,
    // but only the nearer edge owns it, independent of stacking order.
    return held.targets.find(({box,edge}) => {
      if (x < box.left || x >= box.right || y < box.top || y >= box.bottom) return false;
      const left = x - box.left, right = box.right - x, top = y - box.top, bottom = box.bottom - y;
      if (edge === 'top' || edge === 'bottom') return (edge === 'top' ? top : bottom) <= Math.min(left, right);
      if (edge === 'leading' || edge === 'trailing') return (edge === 'leading' ? left : right) < Math.min(top, bottom);
      return true;
    });
  }
  function paint() {
    frame = null;
    const {x,y,targets} = held;
    const next = locate(x,y);
    if (next !== held.over) {
      previewDrop(next);
      for (const target of targets) target.lane.toggleAttribute('data-over', target === next);
    }
    if (ghost.hidden) return;
    // Keep the artwork above a finger, with no side flip through the
    // pointer when approaching an edge in a narrow editor.
    const left = held.touch ? x - held.width / 2 : x + 14;
    const top = held.touch ? y - held.height - 28 : y + 16;
    ghost.style.translate = Math.max(0, Math.min(left, held.maxX)) + 'px ' +
      Math.max(0, Math.min(top, held.maxY)) + 'px';
  }
  on(surface, 'pointerdown', e => {
    if (held || !e.isPrimary || e.button !== 0) return;
    swallow = false;
    const source = e.target.closest?.('[data-edge-handle]');
    if (!source) return;
    const targets = [...surface.querySelectorAll('[data-guide-for]')]
      .filter(lane => JSON.parse(lane.dataset.guideFor).includes(source.dataset.resource))
      .map(lane => ({lane, key:lane.dataset.k, box:lane.getBoundingClientRect(),
        edge:lane.closest('[data-at]')?.dataset.at}));
    if (!targets.length) return;
    held = {source, targets, previews:[], key:source.dataset.k, id:e.pointerId, x:e.clientX, y:e.clientY};
    source.setPointerCapture(e.pointerId);
  });
  on(surface, 'dragstart', e => {
    if (e.target.closest?.('[data-edge-handle]')) e.preventDefault();
  });
  on(surface, 'pointermove', e => {
    if (e.pointerId !== held?.id) return;
    if (!held.moving) {
      if (Math.hypot(e.clientX-held.x,e.clientY-held.y) < 5) return;
      held.moving = swallow = true;
      held.docks = [...surface.querySelectorAll('.w-chrome-body:has(.w-magnify)')];
      held.dock = dockFor(held);
      held.bounds = surface.getBoundingClientRect();
      const bar = surface.querySelector('.w-chrome-body[data-edge="top"]:not(.w-panel *, :has(.w-magnify))');
      held.belowBar = bar ? bar.getBoundingClientRect().bottom : held.bounds.top;
      held.source.setAttribute('data-moving','');
      for (const {lane} of held.targets) lane.setAttribute('data-available','');
      held.touch = e.pointerType === 'touch';
      const label = doc.createElement('span');
      label.textContent = held.source.dataset.title;
      ghost.replaceChildren(label);
      if (held.dock) {
        const tiles = held.dock.querySelectorAll('.w-magnify > button');
        // Bound the floating strip even for a dock with hundreds of pins.
        for (let i = 0; i < Math.min(tiles.length, 6); i++) ghost.append(artwork(tiles[i], 26, false));
      }
      surface.parentElement.append(ghost);
      held.width = ghost.offsetWidth;
      held.maxX = win.innerWidth - held.width;
      held.height = ghost.offsetHeight;
      held.maxY = win.innerHeight - held.height;
    }
    held.x = e.clientX;
    held.y = e.clientY;
    frame ??= win.requestAnimationFrame(paint);
  });
  on(surface, 'pointerup', e => {
    if (held?.id !== e.pointerId) return;
    const source = held.key;
    const drop = held.moving && locate(e.clientX,e.clientY);
    reset();
    if (drop) send({kind:'fire', event:'drop', key:drop.key, source,
      value:[Math.floor(e.clientX-drop.box.left), Math.floor(e.clientY-drop.box.top)]});
  });
  on(surface, 'click', e => {
    if (!swallow || !e.detail || !e.target.closest?.('[data-edge-handle]')) return;
    swallow = false;
    e.preventDefault();
    e.stopImmediatePropagation();
  }, true);
  for (const event of ['pointercancel','lostpointercapture']) on(surface,event,e => {
    if (e.pointerId === held?.id) reset();
  });
  on(win,'blur',reset);
  on(win,'resize',reset);
  on(win,'keydown',e => {
    if (held && e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); reset(); }
  },true);
  return {
    refresh() {
      const lanes = [...surface.querySelectorAll('[data-guide-for]')];
      observeInspector(lanes[0]);
      const allowed = new Set(lanes.flatMap(lane => JSON.parse(lane.dataset.guideFor)));
      const next = new Map();
      for (const source of surface.querySelectorAll('.w-drag-source[data-resource]')) {
        const id = source.dataset.resource;
        source.toggleAttribute('data-edge-handle', allowed.has(id));
        const body = source.closest('.w-chrome-body');
        if (!body || !allowed.has(id)) continue;
        const edge = body.dataset.edge;
        next.set(id, edge);
        // A swap moves two docks. Settle each at its own new edge, without
        // interpolating through the windows or stretching its icons.
        if (!positions.has(id) || positions.get(id) === edge || reduced.matches) continue;
        const from = {top:'0 -16px',bottom:'0 16px',leading:'-16px 0',trailing:'16px 0'}[edge];
        if (from) body.animate([{translate:from,opacity:.55},{translate:'0 0',opacity:1}],
          {duration:220,easing:'cubic-bezier(.2,.85,.25,1)'});
      }
      positions = next;
      if (held && (!surface.contains(held.source) || held.source.dataset.k !== held.key ||
        !held.source.hasAttribute('data-edge-handle') ||
        held.docks?.some(body => !surface.contains(body)) ||
        held.barRows?.some(row => !surface.contains(row)) ||
        held.targets.some(t => !lanes.includes(t.lane) || t.key !== t.lane.dataset.k))) reset();
    },
    dispose() {
      reset();
      layout.disconnect();
      controller.abort();
      for (const handle of surface.querySelectorAll('[data-edge-handle]')) handle.removeAttribute('data-edge-handle');
    },
  };
}

// Crossing the divider on the way to another app should neither flash
// the resize label nor redraw the shell. A press still acts immediately.
const dockGrip = '.w-chrome-body:has(.w-magnify) .w-drawing[data-drag-start][data-hover][aria-label]';
const gripDwell = 110;

// Resolve local content by the live control that presents it. A long
// folder can have thousands of cached previews. Only copy bytes across
// the WASM boundary for pictures near a visible part of the page.
function localPictures(surface, read) {
  const pending = new Set();
  const observer = new IntersectionObserver(entries => {
    for (const {target, isIntersecting} of entries) {
      if (!isIntersecting || !pending.delete(target)) continue;
      observer.unobserve(target);
      if (!surface.contains(target)) continue;
      const key = target.closest('[data-k]')?.dataset.k;
      if (!key) continue;
      const bytes = read(key);
      if (!bytes?.length) continue;
      const url = URL.createObjectURL(new Blob([bytes]));
      target.src = url;
      const release = () => URL.revokeObjectURL(url);
      // A pane may detach during a swap. Complete the reveal on the
      // image itself, and leave the fallback visible on decode failure.
      target.decode().then(() => {
        if (target.src === url && target.naturalWidth) target.dataset.ready = '';
        release();
      }, release);
    }
  }, {rootMargin:'160px'});
  return {
    refresh() {
      for (const img of pending) {
        if (surface.contains(img)) continue;
        observer.unobserve(img);
        pending.delete(img);
      }
      for (const img of surface.querySelectorAll('img.w-portrait[data-portrait]:not([src])')) {
        if (pending.has(img)) continue;
        pending.add(img);
        observer.observe(img);
      }
    },
    dispose() { observer.disconnect(); pending.clear(); },
  };
}

// A list or scroll that handles `in_view` is told what is on screen as it
// changes, once a frame at most, as the native widgets tell it: a list the
// first and last row by the key `reveal` takes, a scroll the part of its
// content shown as its left, top, width and height.
function inViewReports(surface, send) {
  const win = surface.ownerDocument.defaultView;
  const controller = new win.AbortController();
  const told = new WeakMap();
  let frame = 0;
  // A row showing less of itself than this is not on screen.
  const SLIVER = 0.5;
  function clipOf(el) {
    let {top, bottom} = el.getBoundingClientRect();
    top = Math.max(top, 0);
    bottom = Math.min(bottom, win.innerHeight);
    for (let at = el.parentElement; at && at !== surface.parentElement; at = at.parentElement) {
      if (win.getComputedStyle(at).overflowY === 'visible') continue;
      const box = at.getBoundingClientRect();
      top = Math.max(top, box.top);
      bottom = Math.min(bottom, box.bottom);
    }
    return {top, bottom};
  }
  function listShown(list) {
    const rows = [...list.querySelectorAll('[data-row]')].filter(row => row.closest('.w-vlist') === list);
    const {top, bottom} = clipOf(list);
    if (bottom - top <= SLIVER) return [];
    const low = firstVisibleRow(rows, top, SLIVER);
    let last = -1;
    for (let at = low; at < rows.length && rows[at].getBoundingClientRect().top + SLIVER < bottom; at++) last = at;
    return last < low ? [] : [rows[low].dataset.row, rows[last].dataset.row];
  }
  function scrollShown(el) {
    const x = Math.max(0, el.scrollLeft);
    const y = Math.max(0, el.scrollTop);
    return [
      x,
      y,
      Math.max(0, Math.min(el.clientWidth, el.scrollWidth - x)),
      Math.max(0, Math.min(el.clientHeight, el.scrollHeight - y)),
    ];
  }
  function tell() {
    frame = 0;
    for (const el of surface.querySelectorAll('[data-in-view][data-k]')) {
      const shown = el.matches('.w-vlist') ? listShown(el) : scrollShown(el);
      const said = JSON.stringify(shown);
      if (told.get(el)?.said === said && told.get(el)?.key === el.dataset.k) continue;
      told.set(el, {said, key: el.dataset.k});
      send({kind: 'fire', key: el.dataset.k, event: 'in_view', value: shown});
    }
  }
  const schedule = () => { if (!frame) frame = win.requestAnimationFrame(tell); };
  surface.addEventListener('scroll', schedule, {capture: true, passive: true, signal: controller.signal});
  win.addEventListener('resize', schedule, {signal: controller.signal});
  return {
    refresh: schedule,
    dispose() { win.cancelAnimationFrame(frame); controller.abort(); },
  };
}

// Drawings use fractions of the drawing, including coordinates outside
// the box. Keep the original box for a grip that moves during its drag.
function drawingGestures(surface, send, resizeGrip) {
  const win = surface.ownerDocument.defaultView;
  const controller = new win.AbortController();
  const listen = (el, type, handler) => el.addEventListener(type, handler, {signal:controller.signal});
  let held, next, frame;
  const valid = () => held && surface.contains(held.el) && held.el.dataset.k === held.key;
  // Follow shape identity, including invisible hit areas. A redraw can
  // replace every SVG child. Only a real move should pick a new shape.
  let hovered;
  function clearHover() {
    const prior = hovered;
    hovered = null;
    if (prior?.timer) return win.clearTimeout(prior.timer);
    if (prior && surface.contains(prior.el) && prior.el.dataset.k === prior.key) {
      send({kind:'fire', key:prior.key, event:'hover', value:null});
    }
  }
  listen(surface, 'pointermove', event => {
    if (held || event.buttons || event.pointerType === 'touch') return;
    if (!hovered && !event.target.hasAttribute?.('data-idx')) return;
    const shape = event.target.closest?.('.w-drawing[data-hover] > svg > [data-idx]');
    if (!shape) return clearHover();
    const el = shape.parentElement.parentElement;
    const key = el.dataset.k, value = Number(shape.dataset.idx);
    // A divider only lights up after the pointer settles. While crossing
    // it, renew the pending dwell without sending an action to the shell.
    if (hovered?.el === el && hovered.key === key && hovered.value === value && !hovered.timer) return;
    if (hovered?.el !== el || hovered?.timer) clearHover();
    const entry = {el, key, value};
    hovered = entry;
    const enter = () => {
      entry.timer = null;
      send({kind:'fire', key, event:'hover', value});
    };
    if (el.matches(dockGrip)) entry.timer = win.setTimeout(enter, gripDwell);
    else enter();
  });
  listen(surface, 'pointerout', event => {
    if (hovered?.el.contains(event.target) && !hovered.el.contains(event.relatedTarget)) clearHover();
  });
  listen(surface, 'pointercancel', clearHover);
  listen(win, 'blur', clearHover);
  function fire(event, pointer) {
    if (!valid() || !held.el.hasAttribute('data-' + event.replaceAll('_','-'))) return;
    const {left,top,width,height} = held.box;
    const value = pointer && [(pointer.clientX-left)/width,(pointer.clientY-top)/height];
    send({kind:'fire', key:held.key, event, value});
  }
  function flush() {
    frame = null;
    const pointer = next;
    next = null;
    if (!pointer) return;
    fire('drag', pointer);
    fire('drag_at', pointer);
  }
  function reset() {
    const grip = held;
    held = next = null;
    if (grip?.dock) resizeGrip(null);
    win.cancelAnimationFrame(frame);
    frame = null;
    if (grip?.el.hasPointerCapture(grip.id)) grip.el.releasePointerCapture(grip.id);
  }
  function cancel() {
    fire('drag_cancel');
    reset();
  }
  listen(surface, 'pointerdown', e => {
    if (held || e.button !== 0) return;
    const el = e.target.closest?.('.w-drawing:is([data-drag-start],[data-drag],[data-drag-end],[data-press-at],[data-drag-at],[data-release-at])');
    if (!el) return;
    const box = el.getBoundingClientRect();
    if (!box.width || !box.height) return;
    if (hovered?.timer) clearHover();
    held = {el, box, id:e.pointerId, key:el.dataset.k, dock:el.matches(dockGrip)};
    if (held.dock) resizeGrip(el);
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    fire('drag_start', e);
    fire('press_at', e);
  });
  listen(surface, 'pointermove', e => {
    if (held?.id !== e.pointerId) return;
    next = e;
    if (!frame) frame = win.requestAnimationFrame(flush);
  });
  listen(surface, 'pointerup', e => {
    if (held?.id !== e.pointerId) return;
    win.cancelAnimationFrame(frame);
    flush();
    fire('drag_end', e);
    fire('release_at', e);
    reset();
  });
  for (const type of ['pointercancel','lostpointercapture']) listen(surface, type, e => {
    if (held?.id === e.pointerId) cancel();
  });
  listen(win, 'keydown', e => {
    if (held && e.key === 'Escape') { e.preventDefault(); cancel(); }
  });
  listen(win, 'blur', cancel);
  listen(win, 'resize', () => { if (held?.dock) cancel(); });
  return {
    refresh() {
      if (held && !valid()) reset();
      if (hovered && (!surface.contains(hovered.el) || hovered.el.dataset.k !== hovered.key ||
          !hovered.el.hasAttribute('data-hover'))) {
        win.clearTimeout(hovered.timer);
        hovered = null;
      }
    },
    dispose() { win.clearTimeout(hovered?.timer); reset(); controller.abort(); },
  };
}

// Follow the pointer in the layer's logical pixels, even on a zoomed
// desktop. Only the release writes a position or width to the resource.
function panelGestures(surface, send) {
  const win = surface.ownerDocument.defaultView;
  const controller = new win.AbortController();
  const listen = (node, name, fn) => node.addEventListener(name, fn, {signal:controller.signal});
  let drag;
  const settling = new Map();
  const selector = '.w-layer > .w-panel[data-positioned][data-k]';
  const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
  const motions = new Map();
  const changes = new Map();
  function stop(panel) {
    const animation = motions.get(panel);
    motions.delete(panel);
    animation?.cancel();
    if (animation && panel.matches('.w-panel')) stop(panel.querySelector(':scope > .w-panel-body'));
  }
  function stopAll() {
    for (const panel of motions.keys()) stop(panel);
    changes.clear();
  }
  listen(reduced,'change',stopAll);
  listen(win,'resize',stopAll);
  function play(panel, frames, duration) {
    stop(panel);
    if (reduced.matches) return;
    const animation = panel.animate(frames,{duration,easing:'cubic-bezier(.2,.75,.22,1)'});
    motions.set(panel,animation);
    animation.onfinish = () => {
      if (motions.get(panel) === animation) motions.delete(panel);
    };
  }
  // Read only cards whose geometry inputs changed. Use the visible bounds
  // before cancelling an interrupted fold, in the layer's logical pixels.
  function bounds(panel) {
    const layer = panel.parentElement;
    const room = layer.getBoundingClientRect(), box = panel.getBoundingClientRect();
    const scale = room.width / layer.offsetWidth;
    if (!scale || !box.width || !box.height) return null;
    return {translate:(box.x-room.x)/scale+'px '+(box.y-room.y)/scale+'px',
      width:box.width/scale+'px',height:box.height/scale+'px',maxWidth:'100%'};
  }
  function before(incoming) {
    changes.clear();
    if (reduced.matches) return stopAll();
    const next = new Map();
    for (const panel of incoming.querySelectorAll(selector)) next.set(panel.dataset.k,panel);
    for (const panel of surface.querySelectorAll(selector)) {
      const target = next.get(panel.dataset.k);
      if (!target || panel.dataset.record !== target.dataset.record || drag?.panel === panel || settling.has(panel)) continue;
      const folded = ':scope > .w-panel-body:empty';
      if (panel.matches(folded) === target.matches(folded) &&
          panel.getAttribute('style') === target.getAttribute('style')) continue;
      const from = bounds(panel);
      if (from) changes.set(panel,from);
    }
    for (const panel of changes.keys()) stop(panel);
  }
  function transition() {
    for (const panel of motions.keys()) if (!surface.contains(panel)) stop(panel);
    for (const [panel,from] of changes) {
      if (!surface.contains(panel)) continue;
      const to = bounds(panel);
      if (!to) continue;
      if (from.width !== to.width || from.height !== to.height) {
        play(panel,[from,to],210);
        // Reveal the content through the frame without compressing rows
        // or growing a temporary scrollbar on every frame.
        const body = panel.querySelector(':scope > .w-panel-body:not(:empty)');
        if (body) play(body,[{flexShrink:0,opacity:0},{flexShrink:0,opacity:1}],210);
      } else if (from.translate !== to.translate) {
        play(panel,[{translate:from.translate},{translate:to.translate}],170);
      }
    }
    changes.clear();
  }
  function clear(panel) {
    settling.delete(panel);
    delete panel.dataset.handling;
    panel.style.removeProperty('--held-x');
    panel.style.removeProperty('--held-y');
    panel.style.removeProperty('--held-width');
  }
  function cancel() {
    if (!drag) return;
    const {panel, id} = drag;
    drag = null;
    if (panel.hasPointerCapture(id)) panel.releasePointerCapture(id);
    clear(panel);
  }
  function valid() {
    return drag && surface.contains(drag.panel) && drag.panel.dataset.k === drag.key &&
      drag.panel.hasAttribute(drag.resize ? 'data-resizable' : 'data-movable');
  }
  listen(surface, 'pointerdown', e => {
    if (drag || !e.isPrimary || e.button !== 0 || e.target.closest('button,input,select,textarea,a,[contenteditable],[data-ev]')) return;
    const panel = e.target.closest(selector);
    if (!panel) return;
    const resize = e.target === panel && panel.matches('[data-resizable]:has(> .w-panel-body:not(:empty))');
    if (!resize && !e.target.closest('.w-panel[data-movable] > .w-panel-head')) return;
    const parent = panel.parentElement;
    const room = parent.getBoundingClientRect(), box = panel.getBoundingClientRect();
    const scale = room.width / parent.offsetWidth;
    if (!Number.isFinite(scale) || scale <= 0 || (resize && box.right-e.clientX > 8*scale)) return;
    e.preventDefault();
    stop(panel);
    clear(panel);
    panel.setPointerCapture(e.pointerId);
    drag = {id:e.pointerId, panel, key:panel.dataset.k, resize, room, box, scale, x:e.clientX, y:e.clientY};
  });
  function paint({panel,resize,value}) {
    panel.dataset.handling = resize ? 'resize' : 'move';
    if (resize) panel.style.setProperty('--held-width',value+'px');
    else {
      panel.style.setProperty('--held-x',value[0]+'px');
      panel.style.setProperty('--held-y',value[1]+'px');
    }
  }
  function update(e, release) {
    if (!drag || drag.id !== e.pointerId) return;
    if (!valid()) return cancel();
    const {room,box,scale,x,y,resize} = drag;
    const dx = e.clientX-x, dy = e.clientY-y;
    if (drag.value == null && Math.hypot(dx,dy) < 4*scale) return;
    const position = (at, free) => {
      let p = at / scale;
      const end = free / scale;
      if (release && Math.abs(p) < 32) p = 16;
      else if (release && Math.abs(end-p) < 32) p = end-16;
      return Math.round(Math.max(0,Math.min(p,end)));
    };
    drag.value = resize ? Math.round(Math.max(200,Math.min(640,(box.width+dx)/scale)))
      : [position(box.left-room.left+dx,room.width-box.width), position(box.top-room.top+dy,room.height-box.height)];
    paint(drag);
  }
  listen(surface,'pointermove',e => update(e,false));
  listen(surface,'pointerup',e => {
    if (drag?.id !== e.pointerId) return;
    const previous = drag.value;
    update(e,true);
    if (!drag) return;
    if (drag.value == null) return cancel();
    // Keep the drop visible through the command's immediate render, which
    // may still contain the old settings. A newer drag owns its own preview.
    const drop = drag;
    const {panel,key,resize,value} = drop;
    drag = null;
    if (!resize && previous) {
      const dx = previous[0]-value[0], dy = previous[1]-value[1];
      if (dx || dy) play(panel,[{transform:`translate(${dx}px,${dy}px)`},{transform:'none'}],145);
    }
    settling.set(panel,drop);
    const finish = () => { if (settling.get(panel) === drop) clear(panel); };
    send({kind:'fire',key,event:resize?'resized':'moved',value}).then(finish,finish);
  });
  for (const event of ['pointercancel','lostpointercapture']) {
    listen(surface,event,e => { if (drag?.id === e.pointerId) cancel(); });
  }
  listen(win,'blur',cancel);
  listen(win,'resize',cancel);
  listen(win,'keydown',e => { if (drag && e.key === 'Escape') { e.preventDefault(); cancel(); } });
  return {
    before,
    refresh() {
      transition();
      for (const [panel,drop] of settling) {
        if (!surface.contains(panel) || panel.dataset.k !== drop.key) clear(panel);
        else paint(drop);
      }
      if (!valid()) cancel();
      else if (drag.value != null) paint(drag);
    },
    dispose() { stopAll(); cancel(); for (const panel of settling.keys()) clear(panel); controller.abort(); },
  };
}

// Presentation stays local while a gesture is in progress. Only the final
// logical rectangle or resource move goes through the app's action protocol.
function canvasMotion(surface, send) {
  const win = surface.ownerDocument.defaultView;
  const mounted = new Map();
  // A card can be renamed independently of the view it holds. Recheck
  // after content patches, never during camera or pointer animation.
  function captions(map) {
    const changes = [];
    for (const bar of map.querySelectorAll(':scope > .w-map-pins > .canvas-pin > .w-canvas-place > .w-place-controls')) {
      const name = bar.parentElement.getAttribute('aria-label')?.trim() || '';
      const body = bar.parentElement.querySelector(':scope > .w-place-body');
      const heading = name && body?.querySelector('h1,h2,h3,[role="heading"]');
      let caption = name;
      if (heading && heading.textContent.trim() === name) {
        const title = heading.getBoundingClientRect();
        const card = body.getBoundingClientRect();
        if (title.width && title.bottom > card.top && title.top < card.top + bar.getBoundingClientRect().height) {
          caption = '';
        }
      }
      if ((bar.dataset.caption || '') !== caption) changes.push([bar,caption]);
    }
    for (const [bar,caption] of changes) {
      if (caption) bar.dataset.caption = caption;
      else delete bar.dataset.caption;
    }
  }
  function attach(map) {
    const controller = new win.AbortController();
    const listen = (name, fn) => map.addEventListener(name, fn, {signal: controller.signal, passive: false});
    const fixed = map.hasAttribute('data-fixed');
    const accepts = event => map.hasAttribute('data-' + event);
    const points = new Map();
    const initialScale = fixed ? 1 : Number(map.dataset.zoom) || 1;
    let gesture, raf, outline, flight, pendingTouch, opening, chip, fade;
    const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
    const pins = ':scope > .w-map-pins > .canvas-pin';
    const fits = pin => !fixed && (pin?.hasAttribute('data-grows') ||
      pin?.querySelector(':scope > .w-canvas-place > .w-place-controls'));
    // Reflow the contents at the fitted width once. Keep the resulting
    // typesetting stable while the person pans or pinches the canvas.
    let readingScale = 1;
    const cards = pins + '[data-grows][data-item]:not([inert])';
    // A list and its preview can be a whole screen apart on a phone.
    // Offer the other card by name in the empty gutter, outside the plane
    // so the control stays finger-sized at any zoom.
    let pair, jump, neighbour, settled;
    function hideJump() {
      win.clearTimeout(settled);
      jump?.remove();
      neighbour = null;
    }
    function showJump() {
      if (!pair || gesture || flight) return;
      const width = map.clientWidth, height = map.clientHeight;
      const [a,b] = pair;
      const left = pin => x + pin.offsetLeft * scale;
      const right = pin => left(pin) + pin.offsetWidth * scale;
      const fitsAcross = pin => left(pin) >= 0 && right(pin) <= width;
      const [here, other] = fitsAcross(a) ? [a,b] : [b,a];
      // Keep the jump when only part of the neighbour peeks into view.
      // Align it under the readable card, clear of the other one's controls.
      const before = right(other) <= left(here);
      const after = left(other) >= right(here);
      const bottom = y + (here.offsetTop + here.offsetHeight) * scale;
      const name = other.querySelector(':scope > .w-canvas-place')?.getAttribute('aria-label')?.trim();
      // Leave the launcher corner free when the jump sits in the bottom row.
      const start = bottom + 144 > height ? 88 : 12;
      if (!name || width < Math.max(160, start + 100) || !fitsAcross(here) || fitsAcross(other) ||
          (!before && !after) || bottom < 44 || bottom + 68 > height) {
        hideJump();
        return;
      }
      if (!jump) {
        jump = map.ownerDocument.createElement('button');
        jump.type = 'button';
        jump.className = 'w-canvas-neighbour';
        const label = map.ownerDocument.createElement('span');
        label.dir = 'auto';
        jump.append(label);
        jump.addEventListener('click', e => {
          e.stopPropagation();
          const target = neighbour;
          if (!target || !map.contains(target)) return;
          map.focus({preventScroll:true});
          glide(home(target),target);
        });
      }
      neighbour = other;
      if (jump.firstChild.textContent !== name) jump.firstChild.textContent = name;
      jump.dataset.side = before ? 'left' : 'right';
      jump.style.maxWidth = 'min(72%, 22rem, ' + (width - start - 12) + 'px)';
      jump.style.left = before ? Math.max(start, left(here)) + 'px' : '';
      jump.style.right = after ? Math.max(12, width - right(here)) + 'px' : '';
      jump.style.top = Math.round(bottom + 12) + 'px';
      if (!jump.isConnected) map.appendChild(jump);
    }
    const resized = fixed ? null : new win.ResizeObserver(showJump);
    function home(first = map.querySelector(pins)) {
      readingScale = 1;
      if (!fits(first) || !map.clientWidth || !map.clientHeight) return [0,0,initialScale];
      const bounds = pin => [pin.offsetLeft, pin.offsetTop, pin.offsetWidth, pin.offsetHeight];
      let [left,top,width,height] = bounds(first);
      let room = map.clientHeight;
      const fit = (w,h) => Math.min(initialScale, (map.clientWidth-24)/w, (room-24)/h);
      // Keep a pair such as a folder and its preview together while both
      // can still be read. A phone opens on one card at reading size.
      const pair = map.querySelectorAll(cards);
      if (pair.length === 2 && (pair[0] === first || pair[1] === first)) {
        const [a,b,w,h] = bounds(pair[0] === first ? pair[1] : pair[0]);
        const span = Math.max(left+width,a+w) - Math.min(left,a);
        const depth = Math.max(top+height,b+h) - Math.min(top,b);
        // Match OpeningCards. A wider pair can reflow down to two
        // phone-width columns before we need to open on just one.
        const minimum = Math.min(.8, Math.max(2/3, 320 / Math.min(width,w)));
        if (fit(span,depth) >= minimum) {
          left = Math.min(left,a);
          top = Math.min(top,b);
          width = span;
          height = depth;
        } else if ((left+width <= a || a+w <= left) && room > 96 && map.querySelectorAll(pins).length === 2) {
          // Match the native camera on the outward and return trips.
          room -= 72;
        }
      }
      const scale = Math.max(.2, fit(width,height));
      readingScale = Math.max(1, Math.min(2, initialScale / scale));
      // Touch controls grow up from the card edge. Leave room for them
      // even when the saved card sits at the very top of the canvas.
      const above = win.matchMedia('(pointer: coarse)').matches ? band(first) * (readingScale-1) * scale : 0;
      const inset = (room, size, start, extra = 0) =>
        Math.max(12 + extra, Math.min(start * scale, room - 12 - size * scale)) - start * scale;
      return [inset(map.clientWidth, width, left), inset(room, height, top, above), scale];
    }
    let [x,y,scale] = home();
    function leaveOpening() {
      opening?.disconnect();
      opening = null;
    }
    // A hidden pane can acquire its real size after mount. Follow the viewport
    // only until navigation or a change to the leading card's saved rectangle.
    const first = map.querySelector(pins);
    if (fits(first)) {
      const rectangle = first.style.cssText;
      opening = new win.ResizeObserver(() => {
        if (!opening || map.querySelector(pins) !== first || first.style.cssText !== rectangle) {
          leaveOpening();
          return;
        }
        [x,y,scale] = home();
        paint();
      });
      opening.observe(map);
    }
    function stopFlight() {
      if (flight) win.cancelAnimationFrame(flight.frame);
      flight = null;
    }
    function glide(target, destination) {
      leaveOpening();
      stopFlight();
      hideJump();
      const start = [x,y,scale], began = win.performance.now();
      function tick(now) {
        const t = reduced.matches ? 1 : Math.max(0, Math.min(1, (now-began)/200));
        [x,y,scale] = target.map((end,i) => end + (start[i]-end) * (1-t)**3);
        paint();
        flight = t < 1 ? {target, destination, frame:win.requestAnimationFrame(tick)} : null;
        if (!flight) showJump();
      }
      tick(began);
    }
    // A newly placed view can be entirely beyond the screen (Files opens
    // its preview beside the folder). Use saved bounds, never the growing
    // animation's transform. Keep the person's zoom and move only as far
    // as needed, leaving a little room to grab the card by its edges.
    let known;
    function reveal(pin, focus) {
      const width = map.clientWidth, height = map.clientHeight;
      if (!width || !height || gesture || pendingTouch) return;
      const left = x + pin.offsetLeft * scale, top = y + pin.offsetTop * scale;
      const w = pin.offsetWidth * scale, h = pin.offsetHeight * scale;
      let dx = 0, dy = 0;
      const shift = (at, length, room) => {
        if (at >= 0 && at + length <= room) return 0;
        const gap = Math.min(16, Math.max(0, (room - length) / 2));
        return length > room || at < 0 ? gap - at : room - gap - at - length;
      };
      if (focus) {
        // On an oversized card the far edge may hold the focused control.
        // Keep that control visible even if the whole card cannot fit.
        const bounds = map.getBoundingClientRect(), box = focus.getBoundingClientRect();
        if (!bounds.width || !bounds.height || !box.width || !box.height) return;
        const sx = width / bounds.width, sy = height / bounds.height;
        dx = shift((box.left - bounds.left) * sx, box.width * sx, width);
        dy = shift((box.top - bounds.top) * sy, box.height * sy, height);
        // A quick Shift+Tab can return to a visible control while the
        // previous glide is still about to carry it offscreen.
        if (!dx && !dy) {
          if (flight && flight.destination !== pin) stopFlight();
          return;
        }
      }
      if (!focus && opening && (left < 0 || top < 0 || left+w > width || top+h > height)) {
        return glide(home(pin), pin);
      }
      if (!focus || w <= width) dx = shift(left, w, width);
      if (!focus || h <= height) dy = shift(top, h, height);
      if (dx || dy) glide([x + dx, y + dy, scale], pin);
    }
    function refresh() {
      if (!fixed) {
        // Reading updates, reordering and the temporary typing caret must
        // never recenter the canvas. Only reveal the last new place.
        const current = new Set();
        let added;
        const places = map.querySelectorAll(cards);
        for (const pin of places) {
          const key = pin.dataset.item;
          current.add(key);
          if (known && !known.has(key)) added = pin;
        }
        known = current;
        // A caret or departing card can occupy the same gutter.
        const paired = places.length === 2 && map.querySelectorAll(pins).length === 2;
        if (pair && (!paired || pair[0] !== places[0] || pair[1] !== places[1])) {
          resized.disconnect();
          pair = null;
          hideJump();
        }
        if (!pair && paired) {
          pair = places;
          resized.observe(map);
          for (const pin of pair) resized.observe(pin);
        }
        if (added) reveal(added);
      }
      paint();
      showJump();
    }
    listen('focusin', e => {
      if (fixed || !e.target.matches(':focus-visible')) return;
      const pin = e.target.closest('.canvas-pin[data-item][data-grows]');
      if (pin && pin.closest('.w-map') === map) reveal(pin, e.target);
    });
    function overview() {
      let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
      for (const pin of map.querySelectorAll(pins)) {
        left = Math.min(left, pin.offsetLeft);
        top = Math.min(top, pin.offsetTop);
        right = Math.max(right, pin.offsetLeft + pin.offsetWidth);
        bottom = Math.max(bottom, pin.offsetTop + pin.offsetHeight);
      }
      if (!Number.isFinite(left)) return home();
      const fit = Math.max(.2, Math.min(1, (map.clientWidth-48)/(right-left),
        (map.clientHeight-48)/(bottom-top)));
      return [(map.clientWidth-(left+right)*fit)/2, (map.clientHeight-(top+bottom)*fit)/2, fit];
    }
    const position = e => {
      const rect = map.getBoundingClientRect();
      return [e.clientX - rect.x, e.clientY - rect.y];
    };
    const logical = ([u,v]) => [Math.round((u-x)/scale), Math.round((v-y)/scale)];
    function commit(event, value, source) {
      if (!accepts(event)) return;
      const key = map.dataset.k;
      if (accepts('seen')) send({kind:'fire', key, event:'seen',
        value:[...logical([0,0]), Math.round(map.clientWidth/scale), Math.round(map.clientHeight/scale)]});
      send({kind:'fire', key, event, value, source});
      if (event === 'frame' || event === 'press' || event === 'context') {
        map.querySelector(':scope > .w-map-pins > .canvas-pin:last-child [autofocus]')?.focus({preventScroll:true});
      }
    }
    function paint() {
      if (raf) win.cancelAnimationFrame(raf);
      raf = 0;
      const plane = map.querySelector(':scope > .w-map-pins');
      if (!plane) return;
      plane.style.transform = 'translate3d(' + x + 'px,' + y + 'px,0) scale(' + scale + ')';
      // Keep the resize area usable when zoomed out without covering a
      // scrollbar inside the card. Extra reach goes outside the edge.
      const reach = scale < 1 ? String(1 / scale) : '';
      if (plane.style.getPropertyValue('--grip-scale') !== reach) {
        plane.style.setProperty('--grip-scale', reach);
      }
      const reading = readingScale === 1 ? '' : String(readingScale);
      if (plane.style.getPropertyValue('--place-reading-scale') !== reading) {
        plane.style.setProperty('--place-reading-scale', reading);
      }
      const pitch = 24 * (scale < .5 ? scale * 2 : scale);
      map.style.backgroundSize = pitch + 'px ' + pitch + 'px';
      map.style.backgroundPosition = x + 'px ' + y + 'px';
      if (!gesture?.moved) return;
      const {mode, pin, rect, delta} = gesture;
      if (mode === 'drop') {
        pin.style.translate = delta[0] + 'px ' + delta[1] + 'px';
        pin.style.zIndex = '1';
      } else if (mode === 'resize') {
        pin.style.width = rect[2] + 'px';
        pin.style.height = rect[3] + 'px';
        pin.style.maxHeight = 'none';
        // Keep the readout in screen pixels, outside the zoomed plane and
        // the app's patch tree, so it can finish fading after the commit.
        if (!chip) {
          chip = map.ownerDocument.createElement('div');
          chip.className = 'w-pin-size';
          chip.dataset.axis = gesture.axis;
          chip.setAttribute('aria-hidden', 'true');
          surface.parentElement.appendChild(chip);
        }
        const {left, top, band, axis} = gesture;
        const label = rect[2] + ' × ' + (rect[3] - band);
        if (chip.textContent !== label) chip.textContent = label;
        const cx = left + rect[2] * scale * (axis === 'y' ? .5 : 1);
        const cy = top + rect[3] * scale * (axis === 'x' ? .5 : 1);
        chip.style.setProperty('--edge-x', Math.round(cx) + 'px');
        chip.style.setProperty('--edge-y', Math.round(cy) + 'px');
      } else if (mode === 'frame') {
        if (!outline) {
          outline = map.ownerDocument.createElement('div');
          outline.className = 'w-map-outline';
        }
        if (!outline.isConnected) plane.appendChild(outline);
        [outline.style.left, outline.style.top, outline.style.width, outline.style.height] = rect.map(n => n + 'px');
      }
    }
    const schedule = () => {
      if (raf) return;
      raf = win.requestAnimationFrame(paint);
      if (pair) {
        hideJump();
        if (!gesture) settled = win.setTimeout(showJump, 120);
      }
    };
    function zoom(from, to, factor) {
      const next = Math.min(3, Math.max(.2, scale * factor));
      x = to[0] - (from[0] - x) * next/scale;
      y = to[1] - (from[1] - y) * next/scale;
      scale = next;
      schedule();
    }
    function cancel(released = false) {
      if (gesture?.pin && gesture.moved) gesture.pin.style.cssText = gesture.style;
      if (gesture?.grip) {
        delete gesture.grip.dataset.resizing;
        delete map.dataset.resizing;
        if (chip && released && !reduced.matches) {
          fade = chip.animate([{opacity:1}, {opacity:0}], {duration:160, easing:'ease-out'});
          fade.onfinish = event => { if (event.target === fade) removeChip(); };
        } else removeChip();
      }
      gesture = pendingTouch = null;
      if (pair && map.isConnected) showJump();
      outline?.remove();
      points.clear();
    }
    function removeChip() {
      fade?.cancel();
      chip?.remove();
      fade = chip = null;
    }
    listen('wheel', e => {
      if (fixed || e.target.closest('.w-map') !== map) return;
      const magnify = e.ctrlKey || e.metaKey;
      if (!magnify && e.target.closest('.w-map-pin')) return;
      e.preventDefault();
      if (gesture) return;
      leaveOpening();
      stopFlight();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? map.clientHeight : 1;
      const at = position(e);
      if (magnify) zoom(at, at, Math.exp(-e.deltaY * unit * .003));
      else { x -= e.deltaX * unit; y -= e.deltaY * unit; schedule(); }
    });
    listen('keydown', e => {
      if (e.key === 'Escape' && gesture) { e.preventDefault(); cancel(); return; }
      if (fixed || gesture || e.target !== map || e.ctrlKey || e.metaKey || e.altKey) return;
      const [u,v,z] = flight?.target || [x,y,scale];
      const step = {ArrowLeft:[80,0], ArrowRight:[-80,0], ArrowUp:[0,80], ArrowDown:[0,-80]}[e.key];
      if (step) glide([u+step[0], v+step[1], z]);
      else if (e.key === 'Home') glide(home());
      else if (e.key === 'f' || e.key === 'F' || e.key === '!') glide(overview());
      else if (['+','=','-','0'].includes(e.key)) {
        if (e.key === '0') readingScale = 1;
        const next = e.key === '0' ? 1 : Math.min(3, Math.max(.2, z * (e.key === '-' ? .8 : 1.25)));
        const cx = map.clientWidth/2, cy = map.clientHeight/2;
        glide([cx+(u-cx)*next/z, cy+(v-cy)*next/z, next]);
      } else return;
      e.preventDefault();
    });
    listen('contextmenu', e => {
      if (jump?.contains(e.target) || !accepts('context') || e.target.closest('.w-map') !== map || e.target.closest('input,textarea,[contenteditable]')) return;
      e.preventDefault();
      cancel();
      commit('context', [e.target.closest('.w-map-pin')?.dataset.item || '', logical(position(e))]);
    });
    listen('pointerdown', e => {
      if (e.button > 1 || e.target.closest('.w-map') !== map || jump?.contains(e.target)) return;
      stopFlight();
      const start = position(e);
      // A single touch inside an app belongs to the app. Only take
      // capture when a second finger turns that touch into a pinch.
      if (pendingTouch && !gesture && e.pointerType === 'touch') {
        const {id, at} = pendingTouch;
        pendingTouch = null;
        if (map.contains(e.target) && !e.isPrimary) {
          map.setPointerCapture(id);
          points.set(id, at);
          gesture = {mode:'pan', start:at};
        }
      }
      if (gesture) {
        if (fixed || gesture.mode !== 'pan' || e.pointerType !== 'touch' || points.size !== 1) return;
        gesture.moved = true;
      } else {
        const pan = !fixed && e.button === 1;
        const pin = pan ? null : e.target.closest('.w-map-pin');
        const handle = pan ? null : e.target.closest('[data-carries]');
        // Keep horizontal swipes inside a touch toolbar available for paging.
        if (e.pointerType === 'touch' && handle?.classList.contains('shares-document')
            && e.target.closest('.w-toolbar')) return;
        const resize = pan ? null : e.target.closest('.w-pin-grip');
        if (pin && ((!handle && !resize) || e.target.closest('button,input,a,textarea,[contenteditable]'))) {
          if (!fixed && e.pointerType === 'touch' && e.isPrimary) pendingTouch = {id:e.pointerId, at:start};
          return;
        }
        const mode = resize ? 'resize' : handle ? 'drop' :
          e.button === 1 || e.pointerType === 'touch' || !accepts('frame') ? 'pan' : 'frame';
        if ((pin && !accepts(mode)) || (fixed && !pin && !accepts('press'))) return;
        gesture = {mode, pin, handle, start, style:pin?.style.cssText,
          width:pin?.offsetWidth, height:pin?.offsetHeight, tap:e.button === 0};
        if (resize) {
          removeChip();
          const box = pin.getBoundingClientRect();
          const host = surface.parentElement;
          const bounds = host.getBoundingClientRect();
          const axis = resize.dataset.axis || 'xy';
          Object.assign(gesture, {axis, grip:resize, band:band(pin),
            left:box.left - bounds.left + host.scrollLeft, top:box.top - bounds.top + host.scrollTop});
          resize.dataset.resizing = map.dataset.resizing = axis;
        }
        if (fixed && pin) {
          // Cache the available travel before translating the window. This
          // avoids measuring each pin during motion or snapping back on drop.
          const left = pin.offsetLeft, top = pin.offsetTop;
          gesture.room = {left, top, width:map.clientWidth - left, height:map.clientHeight - top};
        }
        map.focus({preventScroll:true});
      }
      e.preventDefault();
      points.set(e.pointerId, start);
      map.setPointerCapture(e.pointerId);
    });
    function move(e) {
      if (pendingTouch?.id === e.pointerId) pendingTouch.at = position(e);
      const prev = points.get(e.pointerId);
      if (!prev) return;
      const at = position(e);
      const g = gesture;
      const dx = g.axis === 'y' ? 0 : at[0]-g.start[0];
      const dy = g.axis === 'x' ? 0 : at[1]-g.start[1];
      if (!g.moved && Math.hypot(dx,dy) < 4) return;
      if (opening && g.mode !== 'frame') leaveOpening();
      g.moved = true;
      points.set(e.pointerId, at);
      if (g.mode === 'pan') {
        if (fixed) return;
        const other = [...points.values()].find(p => p !== at);
        if (other) {
          const mid = p => [(p[0]+other[0])/2,(p[1]+other[1])/2];
          const distance = p => Math.max(1, Math.hypot(p[0]-other[0], p[1]-other[1]));
          zoom(mid(prev), mid(at), distance(at)/distance(prev));
        } else zoom(prev, at, 1);
        return;
      }
      g.delta = [Math.round(dx/scale), Math.round(dy/scale)];
      if (g.room && g.mode === 'drop') {
        g.delta[0] = Math.max(-g.room.left, Math.min(g.room.width - g.width, g.delta[0]));
        g.delta[1] = Math.max(-g.room.top, Math.min(g.room.height - g.height, g.delta[1]));
      }
      const [u,v] = logical(g.start), [a,b] = logical(at);
      g.rect = g.mode === 'resize'
        ? [0,0,g.axis === 'y' ? g.width : Math.max(120,g.width+g.delta[0]),
          g.axis === 'x' ? g.height : Math.max(88 + g.band,g.height+g.delta[1])]
        : [Math.min(u,a),Math.min(v,b),Math.abs(a-u),Math.abs(b-v)];
      if (g.room && g.mode === 'resize') {
        g.rect[2] = Math.min(g.room.width, g.rect[2]);
        g.rect[3] = Math.min(g.room.height, g.rect[3]);
      }
      schedule();
    }
    listen('pointermove', move);
    listen('pointerup', e => {
      if (pendingTouch?.id === e.pointerId) pendingTouch = null;
      if (!points.has(e.pointerId)) return;
      move(e);
      points.delete(e.pointerId);
      if (points.size) return;
      const {mode, moved, handle, pin, rect, delta, tap, start, band:reserved} = gesture;
      cancel(true);
      if (!moved) {
        if (handle?.dataset.ev) send({kind:'fire',key:handle.dataset.k,event:handle.dataset.ev});
        else if (!pin && tap) commit('press', logical(start));
      } else if (mode === 'frame') commit('frame', rect);
      else if (mode === 'resize') commit('resize', [pin.dataset.item, [rect[2], rect[3]-reserved]]);
      else if (mode === 'drop') commit('drop',
        [pin.offsetLeft + delta[0], pin.offsetTop + band(pin) + delta[1]], handle.dataset.carries);
    });
    function band(pin) { return pin.querySelector(':scope > .w-canvas-place > .w-place-controls')?.offsetHeight || 0; }
    for (const type of ['pointercancel','lostpointercapture']) listen(type, e => {
      if (pendingTouch?.id === e.pointerId) pendingTouch = null;
      if (points.has(e.pointerId) && (e.type === 'pointercancel' || e.target === map)) cancel();
    });
    return {refresh, dispose() {
      leaveOpening();
      stopFlight();
      resized?.disconnect();
      pair = null;
      hideJump();
      cancel();
      removeChip();
      controller.abort();
      win.cancelAnimationFrame(raf);
    }};
  }
  return {
    refresh() {
      for (const [el, view] of mounted) {
        if (!surface.contains(el) || !el.matches('.w-map.canvas')) { view.dispose(); mounted.delete(el); }
      }
      for (const el of surface.querySelectorAll('.w-map.canvas')) {
        if (!mounted.has(el)) mounted.set(el, attach(el));
        mounted.get(el).refresh();
        captions(el);
      }
    },
    dispose() { for (const view of mounted.values()) view.dispose(); mounted.clear(); },
  };
}

// The badge extends below the miniature. Reveal the full button, but fit
// the window to the picture in both directions.
function landingRect(tile, fallback) {
  return tile.querySelector(':scope > .w-dock-miniature')?.getBoundingClientRect() ?? fallback ?? tile.getBoundingClientRect();
}

// A new restore button can be entirely outside a crowded dock. Move
// only its strip and aim at the settled position, clear of the edge fade.
// scrollIntoView would also move the desktop or the embedding page.
function revealDockTile(tile, instant, shifts, grow = null) {
  if (!tile) return;
  const rect = tile.getBoundingClientRect();
  const landing = shifts ? landingRect(tile, rect) : rect;
  const lane = tile.closest('.w-chrome-body .w-scroll.strip');
  if (!lane) return landing;
  const across = lane.classList.contains('across');
  const span = across ? lane.clientWidth : lane.clientHeight;
  const range = (across ? lane.scrollWidth : lane.scrollHeight) - span;
  if (!span || range <= 0) return landing;
  const bounds = lane.getBoundingClientRect();
  const scale = across ? bounds.width / lane.offsetWidth : bounds.height / lane.offsetHeight;
  if (!scale) return landing;
  const position = (across ? rect.left - bounds.left : rect.top - bounds.top) / scale;
  const length = (across ? rect.width : rect.height) / scale;
  // A focused button expands on both sides of its resting slot. Allow
  // for that peak and the focus ring before the strip's 24px fade.
  const margin = grow == null ? 24 : 28 + length * grow / 2;
  const fade = Math.min(margin, Math.max(0, (span - length) / 2));
  const delta = position < fade ? position - fade : Math.max(0, position + length + fade - span);
  const at = across ? lane.scrollLeft : lane.scrollTop;
  const min = across && lane.matches(':dir(rtl)') ? -range : 0;
  const to = Math.max(min, Math.min(min + range, at + delta));
  const shift = to - at;
  if (Math.abs(shift) < .5) {
    // A reversal can land on an already visible neighbour before the
    // previous key's smooth scroll has even painted its first frame.
    if (grow != null) lane.scrollBy({left:0, top:0, behavior:'instant'});
    return landing;
  }
  // A distant keyboard jump must expose its face before the first
  // caption frame. Window flights can wait for up to one screen of travel.
  const smooth = !instant && (grow == null ? Math.abs(shift) <= span : position < span && position + length > 0);
  lane.scrollTo({[across ? 'left' : 'top']:to, behavior:smooth ? 'smooth' : 'instant'});
  if (smooth && shifts) {
    shifts.set(lane, {to, across, scale});
  } else shifts?.delete(lane);
  return {x:landing.x - (across ? shift * scale : 0), y:landing.y - (across ? 0 : shift * scale),
    width:landing.width, height:landing.height};
}

// Hover measures the resting slots even while the compositor slides their
// contents into place. Otherwise the first hover caches an intermediate pose.
const settlingSlots = new WeakMap();

// The pointer and caption follow the painted face. Keep the wave on its
// resting grid so a slide never feeds its own movement back into the lift.
function paintedSlot(item) {
  const slide = settlingSlots.get(item.layer);
  if (!slide) return item;
  const {box, prior, scale, motion, path} = slide;
  const progress = motion.effect.getComputedTiming().progress ?? 1;
  const left = 1 - progress;
  const zoom = 1 + (scale - 1) * left;
  let dx = (prior.x - box.x + (prior.width - box.width) / 2) * left;
  let dy = (prior.y - box.y + (prior.height - box.height) / 2) * left;
  if (path) {
    // Sample the compositor's segments without forcing layout for a caption.
    const i = path.findIndex(point => point.offset >= progress);
    const a = path[Math.max(0, i-1)], b = path[i];
    const t = i ? (progress - a.offset) / (b.offset - a.offset) : 0;
    dx = a.x + t * (b.x - a.x);
    dy = a.y + t * (b.y - a.y);
  }
  const rect = new DOMRect(box.x + dx + box.width * (1 - zoom) / 2,
    box.y + dy + box.height * (1 - zoom) / 2, box.width * zoom, box.height * zoom);
  return {rect, zoom, center:item.center + (item.vertical ? dy : dx)};
}

// Match native Attention::pulse. Kick only the remaining distance and
// let a critically damped spring carry the artwork home. The browser
// interpolates the samples for the plate, glyph and counter together.
function launchCurve(height) {
  const slope = height + (1 - height) * Math.E;
  const samples = Array.from({length:33}, (_, i) => {
    const t = i / 4;
    return i === 32 ? 0 : ((height + slope * t) * Math.exp(-t)).toFixed(5);
  });
  return 'linear(' + samples.join(',') + ')';
}
const firstLaunch = launchCurve(0);

// Move the icon plate and its artwork together. The miniature underneath
// and the button holding the pointer must stay registered to the window.
function animateDockArt(tile, frames, timing) {
  // Minimized windows keep a stationary count beside the app mark.
  const parts = tile.hasAttribute('data-landing')
    ? ':scope > button > :not(.w-badge,.w-dot)' : ':scope > button > *';
  return [
    tile.animate(frames, {...timing, pseudoElement:'::before'}),
    ...Array.from(tile.querySelectorAll(parts), part => part.animate(frames, timing)),
  ];
}

// Measure at handoff and on workspace resize. The compositor owns the
// frames in between, including when the canvas is zoomed.
function windowFlights(surface, send) {
  const doc = surface.ownerDocument;
  const reduced = doc.defaultView.matchMedia('(prefers-reduced-motion: reduce)');
  const active = new Map();
  const arriving = new Map();
  const shifts = new WeakMap();
  const retarget = new WeakMap();
  const starts = new Map();
  const shelfItems = '.w-layer:has(> .w-magnify), .w-drawing[data-drag-start]';
  const slots = new Map();
  const slides = new Set();
  const entrances = new Map();
  const slidingLanes = new Map();
  const departures = new Set();
  // Two apps can share an icon. Follow the view's stable key, falling
  // back to the artwork only for tiles without a key.
  const tileKey = tile => tile.dataset.k || tile.dataset.dockArt;
  function runningKey(layer) {
    if (layer.parentElement.hasAttribute('data-run-item')) return;
    const tile = layer.querySelector(':scope > .w-magnify.tiled:not([data-landing])');
    return tile && tileKey(tile);
  }
  // Only keep the painted mark. The button, action and accessibility node
  // leave immediately, even if the app was still growing into its slot.
  function retiringIcon(layer) {
    const tile = layer.querySelector(':scope > .w-magnify');
    const mark = tile?.querySelector(':scope > button > svg.tile-mark');
    if (!mark) return;
    const rect = mark.getBoundingClientRect();
    const host = surface.parentElement;
    if (!rect.width || !host?.offsetWidth) return;
    const bounds = host.getBoundingClientRect();
    const scale = bounds.width / host.offsetWidth;
    if (!scale) return;
    const icon = doc.createElement('span');
    icon.className = 'w-icon app-tile';
    icon.inert = true;
    icon.setAttribute('aria-hidden','true');
    // Above the dock overlay, below the editor.
    icon.style.cssText = 'position:absolute;pointer-events:none;z-index:11;translate:-50% -50%';
    icon.style.left = (host.scrollLeft + (rect.x + rect.width/2 - bounds.x)/scale) + 'px';
    icon.style.top = (host.scrollTop + (rect.y + rect.height/2 - bounds.y)/scale) + 'px';
    // Both the live tile and the standalone app icon inset the glyph by 1/8.
    icon.style.setProperty('--tile-size', rect.width / .75 / scale + 'px');
    for (const prop of ['--tile-0','--tile-1','--tile-2']) {
      icon.style.setProperty(prop, tile.style.getPropertyValue(prop));
    }
    icon.style.opacity = doc.defaultView.getComputedStyle(layer).opacity;
    icon.append(mark.cloneNode(true));
    return icon;
  }
  function depart(icon) {
    surface.parentElement.append(icon);
    // Shrink fast enough to clear the last neighbour as the shelf closes.
    const motion = icon.animate([{opacity:icon.style.opacity, scale:1}, {opacity:0, scale:.18}],
      {duration:145, easing:'cubic-bezier(.2,.62,.32,1)', fill:'forwards'});
    departures.add(motion);
    motion.onfinish = motion.oncancel = () => {
      departures.delete(motion);
      icon.remove();
    };
  }
  function clearSlides(keepEntrances = false) {
    if (!keepEntrances) {
      for (const parts of entrances.values()) for (const motion of parts) motion.cancel();
      entrances.clear();
    }
    for (const motion of departures) {
      motion.effect.target.remove();
      motion.cancel();
    }
    departures.clear();
    for (const motion of slides) {
      settlingSlots.delete(motion.effect.target);
      motion.cancel();
    }
    slides.clear();
    for (const lane of slidingLanes.keys()) delete lane.dataset.sliding;
    slidingLanes.clear();
  }
  function rememberShelf(tiles, next, dropping) {
    slots.clear();
    const incoming = next.querySelectorAll('[data-landing]');
    // An unpinned app opening or closing shifts the whole shelf too. Keep
    // badge updates and focus changes on the path without layout reads.
    if (tiles.length === incoming.length &&
        [...tiles].every((tile, i) => tile.dataset.landing === incoming[i].dataset.landing)) {
      // Local drops settle both the editor and shelf in runGestures.
      // Another view can reorder the same pins without a local gesture.
      const before = surface.querySelectorAll('.w-magnify'), after = next.querySelectorAll('.w-magnify');
      const pin = tile => tile.parentElement?.parentElement?.dataset.runItem;
      if (before.length === after.length && (dropping || [...before].every((tile,i) =>
        pin(tile) === pin(after[i]) && tileKey(tile) === tileKey(after[i])))) return;
    }
    const incomingKeys = new Set(Array.from(next.querySelectorAll('[data-dock-art]'), tileKey));
    for (const lane of surface.querySelectorAll('.w-chrome-body.rounded .w-scroll.strip')) {
      // A scrolling lane has its own reveal motion. Don't compete with it.
      const span = lane.classList.contains('across') ? 'offsetWidth' : 'offsetHeight';
      if (!lane[span] || lane.firstElementChild?.[span] > lane[span]) continue;
      const boxes = new Map();
      const leaving = [];
      for (const layer of lane.querySelectorAll(shelfItems)) {
        const running = runningKey(layer);
        const key = running || layer;
        if (!boxes.has(key)) boxes.set(key, []);
        boxes.get(key).push(layer.getBoundingClientRect());
        if (running && !incomingKeys.has(running)) {
          const icon = retiringIcon(layer);
          if (icon) leaving.push(icon);
        }
      }
      const body = lane.closest('.w-chrome-body');
      const rim = body.getBoundingClientRect();
      const previous = slidingLanes.get(lane);
      if (previous?.motion) {
        const t = previous.motion.effect.getComputedTiming().progress ?? 1;
        for (const key of ['x','y','width','height']) rim[key] += (previous.rim[key] - rim[key]) * (1 - t);
      }
      slots.set(lane, {span, boxes, body, rim, leaving});
    }
    // A second launch redirects the slide without restarting a face's fade.
    clearSlides(true);
  }
  // Lift clear of the unread counters before crossing. A reversal can
  // already be above the shelf, so interpolate to a fixed clearance.
  function pinPath(prior, box, across, edge) {
    const dx = prior.x - box.x + (prior.width - box.width) / 2;
    const dy = prior.y - box.y + (prior.height - box.height) / 2;
    const sign = edge === 'top' || edge === 'leading' ? 1 : -1;
    const peak = sign * (across ? box.height : box.width) * 1.04;
    const start = across ? dy : dx;
    return [[0,0,0], [.14,.015,.79], [.25,.09,.97], [.5,.5,1],
      [.75,.91,.97], [.86,.985,.79], [1,1,0]].map(([offset, travel, lift]) => {
      const along = (across ? dx : dy) * (1 - travel);
      const cross = (offset < .5 ? start * (1 - lift) : 0) + peak * lift;
      return {offset, x:across ? along : cross, y:across ? cross : along};
    });
  }
  // Clip the unscaled backdrop to the same edges as the moving rim. Use
  // relative insets so an embedded desktop and a live hover wave both fit.
  function slideGlass(body, bounds, rim, across, timing) {
    const axis = across ? 'x' : 'y', size = across ? 'width' : 'height';
    const start = (rim[axis] - bounds[axis]) / bounds[size];
    const end = 1 - rim[size] / bounds[size] - start;
    // A shrinking shelf needs the previous strip of wallpaper until
    // the rim catches up. Reserve that space once for the entire slide.
    const bleed = Math.max(0, -start, -end) * (across ? body.offsetWidth : body.offsetHeight);
    const edge = (name, delta) =>
      'calc(var(--' + name + ') + (100% - 2 * var(--bleed)) * ' + delta + ' * var(--dock-stretch))';
    function mask(a, b) {
      const left = edge('start', a), right = edge('end', b);
      return {clipPath:'inset(' + (across ? '0 ' + right + ' 0 ' + left : left + ' 0 ' + right) + ' round 20px)',
        '--slide-bleed':bleed + 'px'};
    }
    return body.animate([mask(start, end), mask(0, 0)],
      {duration:timing.duration, easing:timing.easing, pseudoElement:'::after'});
  }
  function settleShelf() {
    const landing = new Set([...active.values()].map(flight => flight.to));
    for (const [lane, {span, boxes, body, rim, leaving}] of slots) {
      if (!surface.contains(lane) || !lane[span] || lane.firstElementChild?.[span] > lane[span]) continue;
      const moves = [];
      for (const layer of lane.querySelectorAll(shelfItems)) {
        const prior = boxes.get(runningKey(layer) || layer)?.shift();
        const preview = layer.querySelector(':scope > .w-magnify[data-landing]');
        if (!prior) {
          if (preview) moves.push({layer});
          else moves.push({layer, entering:true});
          continue;
        }
        // A window in flight already targets the final preview position.
        if (preview && landing.has(preview.dataset.landing)) continue;
        const box = layer.getBoundingClientRect();
        if (!box.width || !box.height || !prior.width || !prior.height) continue;
        if (['x','y','width','height'].some(k => Math.abs(prior[k] - box[k]) > .5)) {
          moves.push({layer, box, prior});
        }
      }
      const bounds = body.getBoundingClientRect();
      for (const icon of leaving) depart(icon);
      if (!moves.length) continue;
      // When pins trade places, take the travelling shortcut over its
      // neighbours. A normal recenter moves every pin the same way.
      const across = span === 'offsetWidth';
      const axis = across ? 'x' : 'y';
      const pins = moves.filter(m => m.box && m.layer.parentElement.hasAttribute('data-run-item'));
      const crossing = pins.some((m,i) => i &&
        (m.prior[axis] - pins[i-1].prior[axis]) * (m.box[axis] - pins[i-1].box[axis]) < 0);
      const distance = m => Math.hypot(m.prior.x - m.box.x, m.prior.y - m.box.y);
      const traveller = crossing && pins.reduce((a,b) => distance(a) > distance(b) ? a : b);
      const timing = crossing ? {duration:260, easing:'cubic-bezier(.35,0,.25,1)', composite:'add'}
        : {duration:210, easing:'cubic-bezier(.2,.75,.22,1)', composite:'add'};
      const group = {rim};
      const moving = [];
      const rimMoved = ['x','y','width','height'].some(k => Math.abs(bounds[k] - rim[k]) > .5);
      if (rimMoved && bounds.width && bounds.height && rim.width && rim.height) {
        // Resize the painted rim without scaling the hit targets or the
        // backdrop blur. The pointer wave keeps its own transform.
        group.motion = body.animate([{transform:pose(bounds, rim)}, {transform:'none'}],
          {...timing, pseudoElement:'::before'});
        moving.push(group.motion);
        if (body.hasAttribute('data-glass')) moving.push(slideGlass(body, bounds, rim, across, timing));
      }
      for (const {layer, box, prior, entering} of moves) {
        if (entering) {
          // A new resize handle starts directly over the last pin. Let the
          // pins clear its slot before revealing the line. The hit area and
          // the new app button stay full size throughout.
          const fade = layer.matches('.w-drawing')
            ? layer.animate([{opacity:0}, {opacity:1}], {delay:60, duration:120, fill:'backwards'})
            : layer.animate([{opacity:0}, {opacity:1}], {duration:190, easing:'ease-in-out'});
          // Grow only the painted face. The button, pointer wave and
          // next layout all keep using the full slot during the entrance.
          const tile = layer.querySelector(':scope > .w-magnify.tiled:not([data-landing])');
          const parts = [fade];
          if (tile) parts.push(...animateDockArt(tile, {scale:['.18','1']},
            {duration:190, easing:'cubic-bezier(.32,0,.18,1)', composite:'add'}));
          entrances.set(layer, parts);
          fade.oncancel = fade.onfinish = () => {
            if (entrances.get(layer) === parts) entrances.delete(layer);
          };
          continue;
        }
        // Packed rows spend horizontal padding. Scale by the cross axis
        // so the square face never stretches as the gaps close.
        const scale = box && (span === 'offsetWidth' ? prior.height / box.height : prior.width / box.width);
        let path;
        let frames = box && [{transform:pose(box, prior, scale)}, {transform:'none'}];
        if (layer === traveller?.layer) {
          path = pinPath(prior, box, across, body.dataset.edge);
          frames = path.map(({offset,x,y}) => ({
            offset, transform:pose(box, {x:box.x+x, y:box.y+y, width:box.width, height:box.height},
              scale + (1 - scale) * offset),
          }));
        }
        const motion = box
          ? layer.animate(frames, timing)
          : layer.animate([{opacity:0}, {opacity:0, offset:.32}, {opacity:1}], {duration:230});
        if (box) settlingSlots.set(layer, {box, prior, scale, motion, path});
        moving.push(motion);
      }
      let remaining = moving.length;
      if (!remaining) continue;
      slidingLanes.set(lane, group);
      lane.dataset.sliding = '';
      for (const motion of moving) {
        slides.add(motion);
        motion.oncancel = motion.onfinish = () => {
          if (!slides.delete(motion)) return;
          settlingSlots.delete(motion.effect.target);
          remaining--;
          if (!remaining) {
            slidingLanes.delete(lane);
            delete lane.dataset.sliding;
          }
        };
      }
    }
    slots.clear();
  }
  function sample(el) {
    return {rect: el.getBoundingClientRect(), opacity: Number(doc.defaultView.getComputedStyle(el).opacity)};
  }
  // Read the departing tile before the keyed update removes it. If a gesture
  // reverses an unfinished animation, start at the exact pose on screen.
  function before(next, dropping) {
    starts.clear();
    if (reduced.matches || doc.hidden) return;
    const tiles = surface.querySelectorAll('[data-landing]');
    if (tiles.length || active.size) {
      const restored = new Set([...next.querySelectorAll('[data-flight-from]')].map(el => el.dataset.flightFrom));
      for (const tile of tiles) {
        const id = tile.dataset.landing;
        if (restored.has(id)) starts.set(id, {rect: landingRect(tile), opacity: 0, tile:true});
      }
      for (const [frame, flight] of active) {
        if (flight.animation && restored.has(flight.to)) starts.set(flight.to, sample(frame));
      }
    }
    rememberShelf(tiles, next, dropping);
    // The compact shell replaces the front frame and can resize the
    // workspace when the dock overflows. Preserve its actual first pose,
    // including a restore reversed before it finished.
    const leaving = next.querySelectorAll('[data-flight-to]');
    if (leaving.length) {
      const ids = new Set([...leaving].map(el => el.dataset.flightTo));
      for (const frame of surface.querySelectorAll('[data-flight-from]')) {
        const id = frame.dataset.flightFrom;
        if (ids.has(id)) starts.set(id, sample(frame));
      }
    }
  }
  function restore(frame, start) {
    // Map pins normally grow into place. A restore owns the whole movement.
    for (const motion of frame.closest('.w-map-pin')?.getAnimations() ?? []) {
      if (motion.animationName === 'pin-arrive') motion.cancel();
    }
    const box = frame.getBoundingClientRect();
    const {rect, opacity} = start;
    if (!box.width || !box.height || !rect.width || !rect.height) return;
    frame.setAttribute('data-restoring','');
    const animation = animate(frame, box, start.tile ? fitted(box, rect) : rect, box,
      [{opacity, offset:0}, {opacity:1, offset:.32}, {opacity:1, offset:1}],
      {duration:270, easing:'cubic-bezier(.2,.75,.22,1)'}, next => next);
    arriving.set(frame, {animation, from: frame.dataset.flightFrom});
    animation.onfinish = () => {
      if (arriving.get(frame)?.animation !== animation) return;
      arriving.delete(frame);
      frame.removeAttribute('data-restoring');
    };
  }
  function fitted(box, rect, fallback = 1) {
    const scale = rect?.width && rect.height
      ? Math.min(1, rect.width / box.width, rect.height / box.height) : fallback;
    const width = box.width * scale, height = box.height * scale;
    const center = rect ?? box;
    return {x:center.x + (center.width - width) / 2, y:center.y + (center.height - height) / 2, width, height};
  }
  function pose(box, rect, scale) {
    const x = (rect.x + rect.width / 2 - box.x) / box.width * 100 - 50;
    const y = (rect.y + rect.height / 2 - box.y) / box.height * 100 - 50;
    return 'translate(' + x + '%, ' + y + '%) scale(' + (scale ?? rect.width / box.width) + ', ' + (scale ?? rect.height / box.height) + ')';
  }
  function animate(frame, box, start, end, fade, timing, destination) {
    let at = 0;
    const keys = () => [
      ...fade,
      {transform:pose(box, start), offset:at},
      {transform:pose(box, end), offset:1},
    ].sort((a,b) => a.offset - b.offset);
    const animation = frame.animate(keys(), timing);
    const viewport = surface.getBoundingClientRect();
    let width = viewport.width, height = viewport.height;
    const resize = new doc.defaultView.ResizeObserver(() => {
      const area = surface.getBoundingClientRect();
      if (!area.width || !area.height || (area.width === width && area.height === height)) return;
      width = area.width;
      height = area.height;
      redirect();
    });
    function redirect(landing, onlyIfMoved = false, dockOnly = false) {
      if (!surface.contains(frame) || animation.playState === 'idle') return;
      // The existing transform is relative to the new frame by now.
      // Recover its old screen rectangle from the eased animation time.
      // Replacing just the remaining segment keeps the fade and deadline.
      const effect = animation.effect;
      const progress = effect.getComputedTiming().progress;
      if (progress == null || progress >= 1 || progress < at) return;
      const fraction = (progress - at) / (1 - at);
      const current = {};
      for (const key of ['x','y','width','height']) {
        current[key] = start[key] + (end[key] - start[key]) * fraction;
      }
      // A shell patch can change the frame or its parent without a viewport
      // resize. Leave the compositor alone on ordinary content updates.
      if (onlyIfMoved) {
        const painted = frame.getBoundingClientRect();
        if (['x','y','width','height'].every(key => Math.abs(painted[key] - current[key]) < .5)) return;
      }
      // A dock transform cannot change the window's layout. Keep its
      // compositor animation installed and avoid a window layout read.
      if (!dockOnly) effect.setKeyframes([]);
      const next = dockOnly ? box : frame.getBoundingClientRect();
      if (next.width && next.height) {
        box = next;
        start = current;
        end = destination(next, landing);
        at = progress;
      }
      effect.setKeyframes(keys());
    }
    retarget.set(animation, redirect);
    resize.observe(surface);
    const stop = () => {
      resize.disconnect();
      retarget.delete(animation);
    };
    animation.addEventListener('finish', stop, {once:true});
    animation.addEventListener('cancel', stop, {once:true});
    return animation;
  }
  function refresh() {
    for (const [frame, flight] of arriving) {
      if (surface.contains(frame) && frame.dataset.flightFrom === flight.from) {
        retarget.get(flight.animation)?.(null, true);
        continue;
      }
      arriving.delete(frame);
      frame.removeAttribute('data-restoring');
      flight.animation.cancel();
    }
    for (const [frame, flight] of active) {
      if (surface.contains(frame) && frame.dataset.flightTo === flight.to && frame.dataset.k === flight.key) continue;
      active.delete(frame);
      flight.badge?.forEach(motion => motion.cancel());
      flight.animation?.cancel();
    }
    if (starts.size && !reduced.matches && !doc.hidden) {
      for (const frame of surface.querySelectorAll('[data-flight-from]')) {
        const start = starts.get(frame.dataset.flightFrom);
        if (start && frame.animate) restore(frame, start);
      }
    }
    for (const [layer, parts] of entrances) {
      if (!surface.contains(layer)) {
        for (const motion of parts) motion.cancel();
        entrances.delete(layer);
      }
    }
    for (const lane of slidingLanes.keys()) lane.dataset.sliding = '';
    if (slots.size) settleShelf();
    const pending = [...surface.querySelectorAll('[data-flight-to]')].filter(frame => !active.has(frame));
    if (!pending.length && !active.size) return;
    const targets = new Map([...surface.querySelectorAll('[data-landing]')].map(el => [el.dataset.landing, el]));
    // Another minimize can recenter the dock without resizing the desktop.
    // Only the new window gets to scroll the strip. Aim its neighbours at
    // their shifted positions without restarting their motion or fade.
    const moving = [...active.values()].filter(flight => flight.animation);
    for (const frame of pending) {
      const {flightTo: to, k: key, controlPoint} = frame.dataset;
      const flight = {to, key, target:targets.get(to)};
      active.set(frame, flight);
      function finish() {
        if (active.get(frame) !== flight || !surface.contains(frame)) return;
        if (frame.hasAttribute('data-departed')) send({kind: 'fire', key, event: 'departed'});
      }
      const instant = reduced.matches || doc.hidden || !frame.animate;
      const tile = revealDockTile(targets.get(to), instant, shifts);
      if (instant) {
        // Keep this out of the current render. The acknowledgement can morph the tree.
        queueMicrotask(finish);
        continue;
      }
      const from = frame.getBoundingClientRect();
      if (!from.width || !from.height) {
        queueMicrotask(finish);
        continue;
      }
      const point = controlPoint?.split(',').map(Number);
      function destination(box, target) {
        const root = point && !target ? surface.getBoundingClientRect() : null;
        const landing = target ?? (root && {x:root.x + point[0], y:root.y + point[1], width:0, height:0});
        return fitted(box, landing, to ? .06 : .92);
      }
      const start = starts.get(to);
      const opacity = start?.opacity ?? 1;
      flight.tile = tile;
      // Hold the starting opacity until the final approach. An early fade
      // ghosts the text of the newly exposed window through the moving one.
      // A reversed restore may already be partly transparent.
      const fadeAt = tile ? .86 : .68;
      flight.animation = animate(frame, from, start?.rect ?? from, destination(from, tile),
        [{opacity, offset:0}, {opacity, offset:fadeAt}, {opacity:0, offset:1}],
        {duration:to ? 270 : 160, easing:'cubic-bezier(.32,0,.18,1)', fill:'forwards'},
        (next, landing) => {
          if (!landing) {
            const target = [...surface.querySelectorAll('[data-landing]')].find(el => el.dataset.landing === to);
            landing = revealDockTile(target, true, shifts);
          }
          flight.tile = landing;
          return destination(next, landing);
        });
      // Let the app badge resolve as the shrinking window reaches the
      // picture. The window keeps its original target through the pulse.
      const preview = targets.get(to);
      if (preview?.matches('.w-magnify.tiled:has(> .w-dock-miniature)')) {
        flight.badge = animateDockArt(preview, [
          {scale:'.58', opacity:0, easing:'cubic-bezier(.2,.75,.22,1)'},
          {scale:'1.08', opacity:1, offset:.68, easing:'ease-out'},
          {scale:'1', opacity:1},
        ], {duration:150, delay:120, fill:'backwards'});
      }
      flight.animation.onfinish = finish;
    }
    const redirects = [];
    for (const flight of moving) {
      const target = flight.to && targets.get(flight.to);
      flight.target = target;
      const rect = target && projectedLanding(target);
      if (!rect?.width || !rect.height) {
        redirects.push([flight.animation, flight.tile, true]);
        continue;
      }
      const sameTile = sameLanding(flight.tile, rect);
      redirects.push([flight.animation, rect, sameTile]);
    }
    for (const [motion, rect, sameTile] of redirects) retarget.get(motion)?.(rect, sameTile);
  }
  function sameLanding(previous, rect) {
    return previous && ['x','y','width','height'].every(k => Math.abs(previous[k] - rect[k]) <= .5);
  }
  function projectedLanding(target) {
    const rect = landingRect(target);
    const lane = target.closest('.w-scroll.strip');
    const shift = shifts.get(lane);
    if (shift?.across) rect.x -= (shift.to - lane.scrollLeft) * shift.scale;
    else if (shift) rect.y -= (shift.to - lane.scrollTop) * shift.scale;
    return rect;
  }
  // A wave or manual scroll moves the destination without a shell patch.
  // Only sample an in-flight picture in the changing lane. An automatic
  // reveal already points at the final scroll offset.
  function followDock(lane) {
    for (const {target, animation, tile} of active.values()) {
      const redirect = retarget.get(animation);
      if (!redirect || !target || !lane.contains(target)) continue;
      const rect = projectedLanding(target);
      if (rect.width && rect.height && !sameLanding(tile, rect)) redirect(rect, false, true);
    }
  }
  function scrolled(event) {
    const lane = event.target;
    if (!lane.matches?.('.w-scroll.strip')) return;
    if (event.type === 'scrollend') shifts.delete(lane);
    if (active.size && !shifts.has(lane)) followDock(lane);
  }
  surface.addEventListener('scroll', scrolled, true);
  surface.addEventListener('scrollend', scrolled, true);
  function settle() {
    if (!reduced.matches && !doc.hidden) return;
    clearSlides();
    for (const flight of arriving.values()) flight.animation.finish();
    for (const flight of active.values()) {
      flight.badge?.forEach(motion => motion.cancel());
      flight.animation?.finish();
    }
  }
  reduced.addEventListener('change', settle);
  doc.addEventListener('visibilitychange', settle);
  return {
    before,
    refresh,
    followDock,
    // The debounced tilolang layout can move the dock again after CSS reflow.
    resized() {
      clearSlides();
      for (const flight of active.values()) retarget.get(flight.animation)?.();
      for (const flight of arriving.values()) retarget.get(flight.animation)?.();
    },
    dispose() {
      surface.removeEventListener('scroll', scrolled, true);
      surface.removeEventListener('scrollend', scrolled, true);
      reduced.removeEventListener('change', settle);
      doc.removeEventListener('visibilitychange', settle);
      clearSlides();
      for (const flight of arriving.values()) flight.animation.cancel();
      arriving.clear();
      for (const flight of active.values()) {
        flight.badge?.forEach(motion => motion.cancel());
        flight.animation?.cancel();
      }
      active.clear();
    },
  };
}

// The outer layers stay at rest. Measure them before writing transforms so
// the wave never depends on the direction the pointer approached from.
function dockMotion(surface, followDock) {
  const win = surface.ownerDocument.defaultView;
  const reduced = win.matchMedia('(prefers-reduced-motion: reduce)');
  // Delay discovery once. Keep one label alive through the gutters between
  // neighbouring tiles, and follow the moving face without resizing the shelf.
  const hint = surface.ownerDocument.createElement('div');
  hint.className = 'w-dock-label';
  const caption = hint.appendChild(surface.ownerDocument.createElement('span'));
  caption.dir = 'auto';
  const destination = surface.ownerDocument.createElement('span');
  destination.dir = 'auto';
  hint.setAttribute('aria-hidden', 'true');
  const bounds = new win.ResizeObserver(([entry]) => {
    surface.style.setProperty('--dock-width', entry.contentRect.width + 'px');
    surface.style.setProperty('--dock-height', entry.contentRect.height + 'px');
    repositionHint();
  });
  bounds.observe(surface);
  const shortcut = '.w-magnify > button.icon-only[aria-label]';
  let shortcutMenu = null;
  const laneOf = node => node?.closest?.('.w-chrome-body .w-scroll:has(.w-magnify)')
    ?? node?.closest?.('.w-drag-run') ?? null;
  let target, shownTarget, delay, restoreTitle, hintFrame, slideFrame, metrics, keyboard, crossing, discoverAt;
  const glides = new Set();
  function stopGlide() {
    for (const motion of glides) motion.cancel();
    glides.clear();
  }
  let resumeHover = false, lostFocus = false;
  const discover = 190;
  const gutterGrace = 90;
  function releaseTarget() {
    win.clearTimeout(delay);
    discoverAt = null;
    if (target && restoreTitle && !target.hasAttribute('title')) target.title = restoreTitle;
    target = null;
  }
  function hideHint() {
    crossing = null;
    if (active?.pointer) active.pointer.handoff = false;
    releaseTarget();
    if (hintFrame) win.cancelAnimationFrame(hintFrame);
    stopGlide();
    if (slideFrame) win.cancelAnimationFrame(slideFrame);
    slideFrame = hintFrame = metrics = null;
    hint.remove();
    shownTarget = null;
    hint.removeAttribute('data-gap');
    hint.removeAttribute('data-leaving');
  }
  // Pointer positions, slot bounds and the wave use viewport pixels.
  // A shell embedded on a zoomed canvas writes lengths in local CSS pixels.
  function scaleOf(node, bounds) {
    return node.offsetWidth && bounds.width ? bounds.width / node.offsetWidth : 1;
  }
  // Anchor the tip to the new shortcut immediately. Only the text moves,
  // within the padding, from the side the pointer just left.
  function glideText(from, to, side, duration) {
    if (!(duration > 0) || from === to) return;
    const sign = Math.sign(from - to);
    const translate = side ? '0px ' + sign * 2 + 'px' : sign * 5 + 'px 0px';
    const timing = {duration:Math.min(120, duration), easing:'cubic-bezier(.2,.75,.3,1)'};
    for (const line of hint.children) {
      glides.add(line.animate([{translate, opacity:.7}, {translate:'0px 0px', opacity:1}], timing));
    }
  }
  function placeHint(item, offset, previous) {
    // The pointer can be over a divider while its dwell is still pending.
    // Keep the visible name with the face it describes until both change.
    const owner = shownTarget;
    if (!owner || !surface.contains(owner)) return hideHint();
    const host = surface.parentElement;
    if (!metrics) {
      // A wider name at the previous tile's position can briefly add a
      // scrollbar to the host. Measure at the origin so that temporary
      // layout never becomes the cached distance from a tile to its label.
      hint.style.translate = 'none';
      const bounds = host.getBoundingClientRect();
      const scale = scaleOf(host, bounds);
      // Keep fractional label widths without including its entrance scale.
      const label = win.getComputedStyle(hint);
      metrics = {
        scale,
        edge: owner.closest('.w-chrome-body')?.dataset.edge,
        x: bounds.left, y: bounds.top, width: host.clientWidth * scale, height: host.clientHeight * scale,
        w: parseFloat(label.width) * scale, h: parseFloat(label.height) * scale,
        sx: host.scrollLeft * scale, sy: host.scrollTop * scale,
      };
    }
    const {edge, width, height, w, h, sx, sy, scale} = metrics;
    const margin = 4 * scale, gap = 12 * scale;
    const side = edge === 'leading' || edge === 'trailing';
    const near = edge === 'leading' || edge === 'top';
    const face = side ? (near ? 'right' : 'left') : (near ? 'bottom' : 'top');
    let center, tip;
    const lane = active?.geometry;
    if (!item && lane?.wave && !lane.stale && !lane.scrolled && !sizing) {
      item = lane.items.find(tile => tile.button === owner);
      offset = lane.wave.offset;
    }
    if (item) {
      // The text already names this frame's tile. Follow the same transform
      // as its face, without flushing layout to read back each frame's writes.
      const base = side ? (near ? 'left' : 'right') : (near ? 'top' : 'bottom');
      const slot = paintedSlot(item);
      const origin = slot.rect[base];
      const reachOf = (tile, painted) => {
        if (tile.reach == null) {
          const scale = 1 + Number(tile.layer.style.getPropertyValue('--dock-lift'));
          tile.reach = (tile.button.getBoundingClientRect()[face] - painted.rect[base]) / (scale * painted.zoom);
        }
        return tile.reach;
      };
      center = slot.center + (offset + item.advance) * slot.zoom;
      tip = origin + reachOf(item, slot) * slot.zoom * (1 + item.lift);
      // A long caption can cover the outgoing app and its unread badge
      // during a fast handoff. Follow the outer edge of the faces under
      // the caption, including when the screen clamps it into a corner.
      const span = side ? h : w;
      const edgeAt = side ? metrics.y : metrics.x;
      const limit = (side ? height : width) - span - margin;
      const from = edgeAt + Math.max(margin, Math.min(center - span / 2 - edgeAt, limit));
      metrics.index = item.index;
      if (previous && Math.abs(previous.index - item.index) === 1) {
        glideText(previous.center, center, side, lane.duration);
      }
      const pick = near ? Math.max : Math.min;
      const sign = near ? 1 : -1;
      // Walk only the adjacent slots touched by the label.
      for (const step of [-1, 1]) {
        for (let i = item.index + step; i >= 0 && i < lane.items.length; i += step) {
          const other = lane.items[i];
          const adjacent = paintedSlot(other);
          const mid = adjacent.center + (offset + other.advance) * adjacent.zoom;
          const half = (other.extent - other.inset) * adjacent.zoom * (1 + other.lift) / 2;
          if (step < 0 ? mid + half <= from : mid - half >= from + span) break;
          if (!other.button) continue;
          // Bridge a receding peak to the incoming one. On a distant
          // jump the whole group rises together. Follow its current
          // height instead of jumping straight to its final position.
          if (other.lift > other.arrival) {
            tip = pick(tip, origin + item.reach * slot.zoom * (1 + item.arrival));
          }
          // Measure a neighbour once, only if its slot could reach
          // the label. Empty padding must not displace the caption.
          const bound = adjacent.rect[base] + sign * (side ? adjacent.rect.width : adjacent.rect.height) * (1 + other.lift);
          if (pick(tip, bound) !== tip) {
            tip = pick(tip, adjacent.rect[base] + reachOf(other, adjacent) * adjacent.zoom * (1 + other.lift));
          }
        }
      }
    } else {
      const box = owner.getBoundingClientRect();
      center = side ? box.top + box.height / 2 : box.left + box.width / 2;
      tip = box[face];
      // Fixed taskbars have no wave or slot index. Allow the small
      // gap between buttons, but skip the glide across a distant jump.
      if (owner.parentElement.hasAttribute('data-fixed')) {
        metrics.extent = side ? box.height : box.width;
        if (previous?.extent && Math.abs(previous.center - center) < 1.5 * metrics.extent) {
          glideText(previous.center, center, side, fadeDuration(owner));
        }
      }
      // A paused divider can be shorter than the lifted faces on either
      // side. Keep its label beyond both while pointing at the divider.
      if (owner.matches(dockGrip)) {
        const pick = near ? Math.max : Math.min;
        // The grip is inset and can be shorter than the resting tiles.
        if (sizing) tip = pick(tip, owner.closest('.w-chrome-body').getBoundingClientRect()[face]);
        // The previous sibling can be the entire pinned group.
        const geometry = active?.geometry;
        const gap = geometry?.grips.find(entry => entry.grip === owner)?.gap;
        if (gap != null) {
          for (const index of [gap - 1, gap]) {
            const button = geometry.items[index]?.button;
            if (button) tip = pick(tip, button.getBoundingClientRect()[face]);
          }
        }
      }
    }
    // The shelf can keep sliding after the hover spring settles. Follow
    // just the label until the compositor reaches its destination.
    if (slideFrame) win.cancelAnimationFrame(slideFrame);
    slideFrame = null;
    if ((!item?.slide || active?.pressed != null) && settlingSlots.has(item?.layer ?? owner.closest('.w-layer'))) {
      slideFrame = win.requestAnimationFrame(() => {
        slideFrame = null;
        if (!hintFrame && owner === shownTarget && hint.isConnected) placeHint();
      });
    }
    metrics.center = center;
    const left = (side ? tip + (near ? gap : -w - gap) : center - w / 2) - metrics.x;
    const top = (side ? center - h / 2 : tip + (near ? gap : -h - gap)) - metrics.y;
    const dx = sx + Math.max(margin, Math.min(left, width - w - margin));
    const dy = sy + Math.max(margin, Math.min(top, height - h - margin));
    // At a screen corner the label slides inward. Keep its tip on the
    // selected icon instead of pointing at the neighbouring app.
    const anchor = side ? center - metrics.y + sy - dy : center - metrics.x + sx - dx;
    hint.style.setProperty('--tip', Math.round(anchor / scale) + 'px');
    // Fractional scale and dock zoom can settle between device pixels.
    // Keep the label's text sharp without rounding the moving tiles.
    const ratio = win.devicePixelRatio;
    hint.style.translate = Math.round(dx * ratio) / (ratio * scale) + 'px ' + Math.round(dy * ratio) / (ratio * scale) + 'px';
  }
  function showHint() {
    hintFrame = null;
    // A scroll can carry the focused shortcut out of the lane without
    // changing focus. Never pin its name to a different visible shortcut.
    if (keyboard && target) {
      const lane = laneOf(target);
      if (lane) {
        const bounds = lane.getBoundingClientRect();
        const box = target.getBoundingClientRect();
        if (box.right <= bounds.left || box.left >= bounds.right ||
            box.bottom <= bounds.top || box.top >= bounds.bottom) return hideHint();
      }
    }
    renderHint();
  }
  function renderHint(item, offset) {
    if (!target || !surface.contains(target)) return hideHint();
    const restore = target.parentElement.hasAttribute('data-landing');
    const description = target.getAttribute('aria-description');
    // The accessible label names the action. Show the window title on its own.
    const label = (restore && description) || target.getAttribute('aria-label');
    const body = target.closest('.w-chrome-body');
    if (!label || (!sizing && body?.querySelector('[data-edge-handle]'))) return hideHint();
    const edge = body?.dataset.edge ?? 'bottom';
    // Reserve the full lift once. Rewrapping as the icon rises would
    // change the caption's height and force layout on every frame.
    if (edge === 'leading' || edge === 'trailing') {
      const tile = target.matches(dockGrip) ? target : target.parentElement;
      const slot = (tile === target ? tile : tile.parentElement).getBoundingClientRect();
      const bounds = surface.parentElement.getBoundingClientRect();
      const grow = reduced.matches || tile.hasAttribute('data-fixed') ? 0 : Number(tile.style.getPropertyValue('--grow'));
      const space = edge === 'leading' ? bounds.right - slot.right : slot.left - bounds.left;
      hint.style.setProperty('--label-room', Math.max(0, (space - slot.width * grow) / scaleOf(surface.parentElement, bounds) - 16) + 'px');
    } else hint.style.removeProperty('--label-room');
    const previous = !keyboard && !reduced.matches && shownTarget !== target &&
      shownTarget?.matches(shortcut) && metrics?.edge === edge ? metrics : null;
    stopGlide();
    shownTarget = target;
    hint.dataset.edge = edge;
    if (caption.textContent !== label) caption.textContent = label;
    const detail = !restore && target.matches(shortcut) && description;
    if (detail && detail !== label) {
      if (destination.textContent !== detail) destination.textContent = detail;
      if (!destination.parentElement) hint.append(destination);
    } else destination.remove();
    if (!hint.isConnected) surface.parentElement.appendChild(hint);
    metrics = null;
    placeHint(item, offset, previous);
  }
  // A captured divider owns the caption, including on touch and in the
  // editor. Use the shell's actual preview, never an estimate from motion.
  let sizing = false;
  function resizeGrip(grip) {
    hideHint();
    sizing = !!grip;
    hint.toggleAttribute('data-sizing', sizing);
    if (!grip) return;
    stop();
    target = grip;
    hintFrame = win.requestAnimationFrame(showHint);
  }
  function offerHint(event) {
    if (sizing || shortcutMenu) return;
    // A jump can land on a tile's padding just before its face grows
    // under the pointer. Transfer an existing label on that first frame.
    const button = event.target.closest?.(shortcut) ??
      event.target.closest?.(dockGrip) ??
      (hint.isConnected && event.target.matches?.('.w-magnify')
        ? event.target.querySelector(shortcut) : null);
    const focus = event.type === 'focusin';
    if (event.pointerType === 'touch' || event.buttons) return hideHint();
    if (!button || (focus && !button.matches(':focus-visible'))) return;
    // A packed shelf can end exactly between tiles. Reveal its extent
    // once on entry, without flashing the thumb on every crossing.
    if (event.type === 'pointerover' || event.type === 'focusin') {
      const lane = button.closest('.w-scroll.strip');
      if (lane && !lane.contains(event.relatedTarget) && !lane.hasAttribute('data-wave-room')) {
        // Keyboard focus can arrive before the first resize notification.
        if (lane.matches(shelf)) measureLane(lane);
        showPosition(lane, 900);
      }
    }
    const returning = hint.hasAttribute('data-gap');
    if (returning) hint.removeAttribute('data-gap');
    if (hint.hasAttribute('data-leaving')) {
      // The editor can move this same tile to another edge mid-return.
      if (hint.dataset.edge !== (button.closest('.w-chrome-body')?.dataset.edge ?? 'bottom')) hideHint();
      else {
        hint.removeAttribute('data-leaving');
        win.clearTimeout(delay);
        if (button === target) hintFrame ??= win.requestAnimationFrame(showHint);
      }
    }
    if (button === target && focus === keyboard) {
      // A brief exit cancels the divider's dwell. The old shortcut can
      // still own the visible caption when the pointer comes back. Nested
      // pointerovers within the grip must leave a pending timer alone.
      if (returning) {
        win.clearTimeout(delay);
        if (shownTarget !== button && button.matches(dockGrip)) delay = win.setTimeout(showHint, gripDwell);
      }
      return;
    }
    const now = win.performance.now();
    const pass = crossing && crossing.until > now && crossing.lane === laneOf(button) &&
      (crossing.due == null || button.matches(shortcut)) ? crossing : null;
    const warm = (hint.isConnected && laneOf(target) === laneOf(button)) ||
      (pass && (pass.due == null || pass.due <= now));
    crossing = null;
    if (warm) releaseTarget();
    else hideHint();
    keyboard = focus;
    target = button;
    restoreTitle = button.title;
    if (restoreTitle) button.removeAttribute('title');
    if (warm && button.matches(dockGrip)) {
      if (hintFrame) win.cancelAnimationFrame(hintFrame);
      hintFrame = null;
      delay = win.setTimeout(showHint, gripDwell);
    } else if (warm || focus) hintFrame ??= win.requestAnimationFrame(showHint);
    else {
      discoverAt = pass?.due ?? now + discover;
      delay = win.setTimeout(showHint, discoverAt - now);
    }
  }
  function crossGutter(lane, moving = false) {
    win.clearTimeout(delay);
    if (moving) {
      if (hint.dataset.gap !== 'moving') hint.dataset.gap = 'moving';
      delay = win.setTimeout(() => crossGutter(lane), gutterGrace);
      return;
    }
    hint.setAttribute('data-gap', '');
    delay = win.setTimeout(() => {
      // A lifted face can reach the pointer before the browser dispatches
      // pointerover. Check once when the gutter grace period expires.
      const {run, pointer, fixed} = active ?? {};
      if (lane === run && pointer && !pointer.layer && !fixed && !keyboard) {
        const hit = surface.ownerDocument.elementFromPoint(pointer.x, pointer.y);
        if (hit && lane.contains(hit) && hit.closest(shortcut)) return offerHint({target:hit});
      }
      hideHint();
      // A slow pass across the divider can outlast the label. Drop the
      // old name but don't charge another discovery delay for the next app.
      crossing = {lane, until:win.performance.now() + discover};
    }, gutterGrace);
  }
  function exitHint(event) {
    if (sizing) return;
    if (!target || target.contains(event.relatedTarget)) return;
    if (event.type === 'focusout' && !keyboard) return;
    if (event.type === 'pointerout' && keyboard) return;
    if (hint.hasAttribute('data-leaving')) return;
    const lane = laneOf(target);
    if (!hint.isConnected && discoverAt != null && lane?.contains(event.relatedTarget) &&
        event.type === 'pointerout' && target.matches(shortcut)) {
      // Discover the dock once during a sweep. Cancel the old app's
      // timer in the gap, but carry its deadline to the next face.
      const due = discoverAt;
      hideHint();
      crossing = {lane, due, until:win.performance.now() + gutterGrace};
    } else if (hint.isConnected && lane && lane.contains(event.relatedTarget)) {
      if (hint.dataset.gap !== 'moving') crossGutter(lane);
    } else if (hint.isConnected && event.type === 'pointerout' && !reduced.matches) {
      // Keep following the receding face. A quick return reverses the
      // same transition, without a second discovery delay or a stale copy.
      win.clearTimeout(delay);
      hint.setAttribute('data-leaving', '');
      delay = win.setTimeout(hideHint, discover);
    } else hideHint();
  }
  // Transforming a tile can generate pointer boundary events even though the
  // mouse hasn't moved. Only real input takes over from keyboard navigation.
  surface.addEventListener('pointerover', event => {
    if (!lostFocus && active?.pressed == null && !(keyboard && target) && !active?.pointer?.layer) offerHint(event);
  });
  function focusShortcut(button, relatedTarget) {
    const tile = button.parentElement;
    const slot = tile.closest('.w-layer');
    if (slot) {
      const grow = reduced.matches || tile.hasAttribute('data-fixed') ? 0 : Number(tile.style.getPropertyValue('--grow'));
      revealDockTile(slot, reduced.matches, null, grow);
    }
    const focus = {type:'focusin', target:button, relatedTarget};
    move(focus);
    offerHint(focus);
  }
  surface.addEventListener('focusin', event => {
    if (event.target.matches?.(shortcut) && event.target.matches(':focus-visible')) focusShortcut(event.target, event.relatedTarget);
  });
  surface.addEventListener('focusout', event => {
    exitHint(event);
    if (active?.pointer?.layer?.contains(event.target)) {
      active.leave();
      resumeHover = true;
    }
  });
  // A wheel takes over from keyboard focus even when the mouse hasn't
  // moved. Keep DOM focus, but never tether a label to an offscreen icon.
  let rolling, revealDelay;
  function cancelReveal() {
    if (revealDelay == null) return;
    win.clearTimeout(revealDelay);
    revealDelay = null;
  }
  function interrupt() {
    cancelReveal();
    if (!rolling) return;
    const {lane, smooth} = rolling;
    rolling = null;
    if (smooth) lane.scrollBy({left:0, top:0, behavior:'instant'});
  }
  // Only a deliberate pause on a clipped shortcut should pull it into
  // view. A wheel, a returning wave or a redraw under a still pointer
  // must never initiate another scroll. Measure once after the lift.
  function offerReveal(event) {
    cancelReveal();
    const lane = active?.run;
    if (rolling || event.buttons || !lane?.hasAttribute('data-dock-overflow')) return;
    const {clientX:x, clientY:y} = event;
    revealDelay = win.setTimeout(() => {
      revealDelay = null;
      if (rolling || keyboard || !target || target !== shownTarget || active?.run !== lane || !lane.isConnected ||
          !target.matches(shortcut) || !target.contains(surface.ownerDocument.elementFromPoint(x,y))) return;
      const across = lane.classList.contains('across');
      const bounds = lane.getBoundingClientRect();
      const face = target.getBoundingClientRect();
      const start = across ? 'left' : 'top', end = across ? 'right' : 'bottom';
      const scale = across ? bounds.width / lane.offsetWidth : bounds.height / lane.offsetHeight;
      if (!scale || face[end] - face[start] > bounds[end] - bounds[start]) return;
      // Keep the original point inside the face, even at the last pixel
      // of the lane. The wave recedes from the fade as the tile rises.
      const point = across ? x : y;
      if (point < face[start] + 2 * scale || point > face[end] - 2 * scale) return;
      const delta = face[start] < bounds[start]
        ? Math.max(face[start] - bounds[start] - 4 * scale, face[start] - point + 2 * scale)
        : face[end] > bounds[end]
          ? Math.min(face[end] - bounds[end] + 4 * scale, face[end] - point - 2 * scale) : 0;
      const range = across ? lane.scrollWidth - lane.clientWidth : lane.scrollHeight - lane.clientHeight;
      const sign = across && lane.matches(':dir(rtl)') ? -1 : 1;
      const at = sign * (across ? lane.scrollLeft : lane.scrollTop);
      const to = Math.max(0, Math.min(range, at + sign * delta / scale));
      if (Math.abs(to - at) < 1) return;
      rolling = {lane, smooth:true, to, reveal:target, pointer:active.pointer};
      lane.scrollTo({[start]:to * sign, behavior:'smooth'});
    }, discover + gutterGrace);
  }
  function wheel(event, lane) {
    cancelReveal();
    if (rolling?.reveal) interrupt();
    const vertical = !lane.classList.contains('across');
    const span = vertical ? lane.clientHeight : lane.clientWidth;
    const range = (vertical ? lane.scrollHeight : lane.scrollWidth) - span;
    if (range <= 0) return;
    const sign = !vertical && lane.matches(':dir(rtl)') ? -1 : 1;
    const at = sign * (vertical ? lane.scrollTop : lane.scrollLeft);
    const step = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? span : 1;
    const horizontal = !vertical && Math.abs(event.deltaX) >= Math.abs(event.deltaY);
    const delta = (horizontal ? event.deltaX * sign : event.deltaY) * step;
    if (!delta) return;
    // Preserve native trackpad momentum. Ease coarse wheel detents and
    // accumulate against their destination so a fast spin loses no steps.
    const detent = !event.deltaX && Math.abs(delta) >= 48;
    const smooth = detent && !reduced.matches;
    // Reversing means going back from the visible icons. Discard the
    // unfinished travel, including a fling still waiting for its first frame.
    if (rolling && (rolling.lane !== lane || !smooth || (rolling.to - at) * delta < 0)) interrupt();
    const from = smooth && rolling?.smooth ? rolling.to : at;
    const to = Math.min(range, Math.max(0, from + delta));
    if (to === from) {
      if (from !== at) event.preventDefault();
      return;
    }
    hideHint();
    if (active?.pointer?.layer) move(event);
    rolling = {lane, smooth, to};
    // Even in reduced motion a wheel step must land immediately. Native
    // vertical wheel scrolling can animate independently of the preference.
    if (horizontal || (vertical && !detent)) return;
    lane.scrollTo({[vertical ? 'top' : 'left']:sign * to, behavior:smooth ? 'smooth' : 'instant'});
    event.preventDefault();
  }
  surface.addEventListener('scrollend', event => {
    if (rolling?.lane !== event.target) return;
    const {lane} = rolling;
    rolling = null;
    // The pointer can cross several shortcuts while a wheel step coasts.
    // Use the current hover in this lane, including when a badge is under it.
    const hit = lane.querySelector(`:hover:is(${shortcut}, ${dockGrip})`);
    if (hit) offerHint({target:hit});
  }, true);
  surface.addEventListener('pointerdown', interrupt, true);
  surface.addEventListener('keydown', interrupt, true);
  reduced.addEventListener('change', interrupt);
  surface.addEventListener('pointerdown', hideHint);
  // Touch sorting and the taskbar position marker use the same resting
  // bounds. Observe both the lane and the run so opening another app
  // updates the marker even when the taskbar itself hasn't resized.
  const touch = win.matchMedia('(any-pointer: coarse)');
  const taskbar = '.w-chrome-body[data-reserve]:not(.rounded) .w-scroll.strip.across:has(.w-magnify)';
  const shelf = '.w-chrome-body.rounded .w-scroll.strip:has(.w-magnify)';
  const sizes = new win.ResizeObserver(entries => {
    const lanes = new Set(entries.map(({target}) => target.closest('.w-scroll')));
    for (const lane of lanes) if (lane) measureLane(lane);
  });
  function measureLane(lane) {
    const vertical = !lane.classList.contains('across');
    const span = vertical ? lane.clientHeight : lane.clientWidth;
    const total = vertical ? lane.scrollHeight : lane.scrollWidth;
    lane.toggleAttribute('data-touch-sort', touch.matches && span >= total);
    // A few pixels of tile padding can extend past the last face.
    const overflow = span > 0 && total - span > 4;
    if (lane.matches(shelf)) {
      lane.toggleAttribute('data-dock-overflow', overflow);
      if (overflow) lane.style.setProperty('--dock-visible', span / total);
      else lane.style.removeProperty('--dock-visible');
    } else if (lane.matches(taskbar)) {
      lane.toggleAttribute('data-taskbar-overflow', overflow);
      if (overflow) {
        lane.style.setProperty('--taskbar-span', span + 'px');
        lane.style.setProperty('--taskbar-visible', span / total);
      } else {
        lane.style.removeProperty('--taskbar-span');
        lane.style.removeProperty('--taskbar-visible');
      }
    }
  }
  function observeLanes() {
    sizes.disconnect();
    const docks = taskbar + ', ' + shelf;
    const selector = touch.matches ? docks + ', .w-scroll:has(.w-drag-run[data-reorder] .w-magnify)' : docks;
    for (const lane of surface.querySelectorAll(selector)) {
      sizes.observe(lane);
      if (lane.firstElementChild) sizes.observe(lane.firstElementChild);
    }
  }
  touch.addEventListener('change', observeLanes);
  // The resize observer measures the strip. Brighten its marker without
  // reading layout on scroll, even while a trackpad fling is coasting.
  const indicators = new Map();
  function showPosition(lane, duration = 420) {
    if (!lane.hasAttribute?.('data-dock-overflow')) return;
    const timer = indicators.get(lane);
    if (timer) win.clearTimeout(timer);
    lane.toggleAttribute('data-scrolling', true);
    indicators.set(lane, win.setTimeout(() => {
      lane.removeAttribute('data-scrolling');
      indicators.delete(lane);
    }, duration));
  }
  // Scrolling a document (including follow-end during a streamed reply)
  // doesn't move the dock. Keep its label and cached anchors intact.
  surface.addEventListener('scroll', event => {
    if (event.target === active?.run) cancelReveal();
    showPosition(event.target);
    for (const wave of waves.values()) wave.scroll(event.target);
    if (sizing || !target || !event.target.contains(target)) return;
    const revealing = rolling?.reveal === target && rolling.lane === event.target;
    if (revealing && !active?.fixed) return; // The wave anchors its own caption.
    if (revealing || (keyboard && target === surface.ownerDocument.activeElement)) {
      hintFrame ??= win.requestAnimationFrame(showHint);
    } else hideHint();
  }, true);
  surface.addEventListener('pointerout', event => {
    if (!otherPointer(event)) exitHint(event);
  });
  surface.addEventListener('keydown', event => {
    if (event.key === 'Escape') return hideHint();
    if (!event.target.matches?.(shortcut)) return;
    const lane = laneOf(event.target);
    if (!lane) return;
    const next = navigateStrip(event, lane, shortcut, event.target.parentElement.classList.contains('vertical'));
    // Home at the first icon after a wheel scroll won't fire focusin.
    if (next === event.target) focusShortcut(next, next);
  });
  // A split or a viewport resize can move a focused shortcut without
  // another focus event. Keep the same label and recompute its clamping.
  function repositionHint() {
    if (!target || !hint.isConnected) return;
    if (hint.hasAttribute('data-leaving')) return hideHint();
    if (!keyboard && !sizing && !target.matches(':hover')) return hideHint();
    metrics = null;
    hintFrame ??= win.requestAnimationFrame(showHint);
  }
  win.addEventListener('resize', repositionHint);
  // Only the current dock owns input and the label. Keep a previous dock
  // alive just until its return settles so a fast crossing or reversal
  // never snaps the icons, divider or glass back to their resting sizes.
  const waves = new Map();
  // Fixed tiles fade in CSS after their lane stops scheduling frames. Keep
  // their last highlight available for a reversal without running a timer.
  const fadingLights = new WeakMap();
  // Match the tile gradient. Do not measure a fixed taskbar or request
  // follow-up frames to animate a highlight the user's theme suppresses.
  const shine = win.matchMedia('(forced-colors: none) and (prefers-contrast: no-preference) and (prefers-reduced-transparency: no-preference)');
  let lit = shine.matches;
  function shineChanged() {
    lit = shine.matches;
    if (lit && active?.pointer) active.refreshLane();
  }
  shine.addEventListener('change', shineChanged);
  let active = null;
  function createWave(run) {
    const appFace = '.w-magnify.tiled:not([data-landing])';
    let pointer, frame, pressed, fixedSlot, raised, fixed = false;
    // A stationary mouse can still match :hover after End or an arrow key.
    // Give the artwork to the same input as the wave, leaving focus intact.
    function raise(tile) {
      if (raised !== tile) {
        if (fixedSlot?.light != null) {
          fadingLights.set(fixedSlot.tile, {light:fixedSlot.light, until:win.performance.now() + fixedSlot.duration});
          fixedSlot = null;
        }
        raised?.removeAttribute('data-aimed');
        tile?.setAttribute('data-aimed', '');
        raised?.removeAttribute('data-raised');
        raised?.style.removeProperty('--dock-cue');
        raised = tile;
      }
      if (!tile) return;
      const stationary = tile.hasAttribute('data-fixed');
      const cue = stationary || !geometry ? 0
        : falloff(Number(tile.style.getPropertyValue('--grow')) * geometry.capacity / .15);
      tile.toggleAttribute('data-raised', stationary || cue > 0);
      if (cue) tile.style.setProperty('--dock-cue', cue.toFixed(4));
      else tile.style.removeProperty('--dock-cue');
    }
    let geometry, lastTime, axis, strength = 0, velocity = 0, leaving = false;
    // The wave transforms the children. The resting layers never move with it.
    // Remeasure only when layout or a shell update changes their anchors.
    // ResizeObserver reports every box once on subscription. The first
    // lift may already have measured that exact layout. Compare just the
    // three anchors in the observer's clean layout phase, before scheduling
    // another read of every shortcut after the first transform writes.
    let initialBoxes;
    const observer = new win.ResizeObserver(entries => {
      const boxes = initialBoxes;
      initialBoxes = null;
      if (boxes && entries.every(({target}) => {
        const before = boxes.get(target);
        if (!before) return false;
        const after = target.getBoundingClientRect();
        return before.x === after.x && before.y === after.y &&
          before.width === after.width && before.height === after.height;
      })) return;
      invalidate();
    });
    let restFrame;
    function cancelRest() {
      if (restFrame != null) win.cancelAnimationFrame(restFrame);
      restFrame = null;
    }
    function resolveHover() {
      restFrame = null;
      if (active !== wave || !pointer || pointer.layer || (!pointer.handoff && !target)) return;
      pointer.handoff = false;
      const hit = surface.ownerDocument.elementFromPoint(pointer.x, pointer.y);
      if (!hit || !run.contains(hit)) hideHint();
      else if (hit.closest(shortcut) || hit.closest(dockGrip)) offerHint({target:hit});
      // A moving face can lend its name to a narrow gutter. If it
      // stops short of the pointer, let that same grace period end.
      else if (hint.isConnected && !hint.hasAttribute('data-leaving')) crossGutter(run);
    }
    function schedule() {
      cancelRest();
      if (frame || pressed != null) return;
      lastTime ??= win.performance.now();
      frame = win.requestAnimationFrame(paint);
    }
    function invalidate() {
      fixedSlot = null;
      if (geometry) geometry.stale = true;
      if (pointer && (!fixed || (lit && raised))) schedule();
    }
    // Scrolling the strip translates all resting slots equally. Read one
    // anchor in viewport pixels so zoom, RTL and fractional scroll offsets
    // use the same coordinates as the pointer.
    function followStrip() {
      const {items, vertical} = geometry;
      const first = items[0];
      const rect = first.layer.getBoundingClientRect();
      const delta = (vertical ? rect.top + rect.height / 2 : rect.left + rect.width / 2) - first.center;
      // Carry the lifted face with its reveal. Let the normal jump
      // correction give the offset back as soon as the hand moves.
      if (pointer && geometry.revealing === pointer) {
        pointer.bias = (pointer.bias ?? 0) + delta;
      }
      for (const item of items) item.center += delta;
      geometry.revealing = null;
      geometry.scrolled = false;
    }
    function resetWave() {
      cancelRest();
      if (frame) win.cancelAnimationFrame(frame);
      observer.disconnect();
      initialBoxes = undefined;
      const body = run.closest('.w-chrome-body');
      if (!fixed) {
        body?.style.removeProperty('--dock-bleed');
        body?.style.removeProperty('--dock-stretch');
        body?.style.removeProperty('--dock-offset');
        for (const grip of run.querySelectorAll('.w-drawing[data-drag-start]')) grip.style.removeProperty('--grip-shift');
        body?.style.removeProperty('--handle-shift');
        run.removeAttribute('data-wave-room');
        run.style.removeProperty('--dock-start-limit');
        run.style.removeProperty('--dock-end-limit');
        run.style.removeProperty('--dock-pack');
        run.style.removeProperty('--dock-density');
        for (const layer of run.querySelectorAll('.w-layer:has(> .w-magnify)')) {
          layer.style.removeProperty('--dock-pack');
          layer.style.removeProperty('--dock-light');
          layer.style.removeProperty('--dock-lift');
          layer.style.removeProperty('--dock-shift');
        }
        followDock(run);
      }
      fixedSlot = null;
      strength = velocity = 0;
      leaving = false;
      axis = lastTime = geometry = frame = null;
    }
    function stop() {
      raise(null);
      pointer = pressed = null;
      resetWave();
      waves.delete(run);
      if (active === wave) active = null;
    }
    // A late frame may still be queued for the old direction. Count
    // only the time since the reversal, starting at the painted height.
    function setLeaving(next) {
      if (leaving === next) return;
      leaving = next;
      if (frame) lastTime = win.performance.now();
    }
    function loseFocus() {
      // Pointerup can go to the other window. Release the held frame
      // without dispatching a click or jumping to the resting pose.
      pressed = null;
      leave();
    }
    function leave() {
      if (!strength) return stop();
      raise(null);
      pointer = null;
      setLeaving(true);
      schedule();
    }
    // Same compact, twice-differentiable curve as Magnify::target.
    function falloff(distance) {
      const t = Math.max(0, Math.min(1, 1 - distance));
      return t ** 3 * (10 + t * (6 * t - 15));
    }
    function directStep(step, left, fraction) {
      if (step * left <= 0) return 0;
      const direct = falloff((fraction - .16) / .34);
      return Math.sign(step) * Math.min(Math.abs(step), Math.abs(left)) * direct;
    }
    function liftAt(item, axis, support, skew = 0) {
      if (!item.extent) return 0;
      let delta = axis - item.center;
      // The divider occupies physical space, but is not another shortcut.
      // Cross it in one pitch. Keep the real centres for light, hit testing
      // and grip travel, and leave the slope unchanged at both centres.
      if (item.bridge) {
        const {start, span, extra} = item.bridge;
        delta -= extra * falloff(1 - (axis - start.center) / span);
      }
      // Skew the neighbours while keeping full lift on the shortcut hit.
      if (skew) delta += skew * falloff(1 - Math.abs(delta) / (1.5 * item.extent));
      if (item.shoulder != null) {
        // Match native Magnify. At whole pitches the two neighbours
        // trade equal amounts of lift. Blend those curves instead of
        // stretching one, so icons do not swell together at the seam.
        const distance = Math.abs(delta) / item.step;
        const narrow = falloff(distance);
        return item.grow * (narrow + item.shoulder * (falloff(distance / 2) - narrow));
      }
      return item.grow * falloff(Math.abs(delta) / (support * item.extent));
    }
    function measure() {
      const tiles = run.querySelectorAll('.w-layer > .w-magnify');
      if (!tiles.length) return null;
      const vertical = tiles[0].classList.contains('vertical');
      const span = vertical ? 'offsetHeight' : 'offsetWidth';
      const viewport = surface.getBoundingClientRect();
      const laneBox = run.getBoundingClientRect();
      if (initialBoxes === undefined) {
        initialBoxes = new Map([[surface, viewport], [run, laneBox]]);
        const strip = run.firstElementChild;
        if (strip) initialBoxes.set(strip, strip.getBoundingClientRect());
      }
      const scale = scaleOf(surface, viewport);
      let peakZoom = 0;
      const items = Array.from(tiles, tile => {
        const layer = tile.parentElement;
        const rect = settlingSlots.get(layer)?.box ?? layer.getBoundingClientRect();
        const extent = vertical ? rect.height : rect.width;
        const center = (vertical ? rect.top : rect.left) + extent / 2;
        const grow = Number(tile.style.getPropertyValue('--grow'));
        peakZoom = Math.max(peakZoom, grow);
        const button = tile.querySelector(':scope > button');
        // The size slider zooms each tile, while offsetWidth/Height report
        // its unzoomed size. Keep two pixels of breathing room per button.
        const inset = button && grow && tile[span]
          ? Math.max(0, extent * (1 - button[span] / tile[span]) - 2 * scale) : 0;
        return {layer, button, rect, center, extent, grow, inset, vertical, zoom:1, pack:0};
      });
      // A dock has either a divider or a resize handle at each end.
      // Record the gap each one occupies in physical order, including RTL.
      const reversed = items.length > 1 ? items[0].center > items.at(-1).center
        : !vertical && win.getComputedStyle(run).direction === 'rtl';
      if (reversed) items.reverse();
      items.forEach((item, index) => { item.index = index; });
      const grips = Array.from(run.querySelectorAll('.w-drawing[data-drag-start]'), grip => {
        const after = reversed ? win.Node.DOCUMENT_POSITION_FOLLOWING : win.Node.DOCUMENT_POSITION_PRECEDING;
        const index = items.findIndex(item => item.layer.compareDocumentPosition(grip) & after);
        return {grip, gap:index < 0 ? items.length : index};
      });
      // A new running app or preview can shift every slot. Keep each
      // surviving face at its painted lift as it slides to the new slot.
      const sliding = [];
      if (geometry?.vertical === vertical) {
        let byLayer;
        items.forEach((item, i) => {
          let old = geometry.items[i];
          if (old?.layer !== item.layer) {
            byLayer ??= new Map(geometry.items.map(tile => [tile.layer, tile]));
            old = byLayer.get(item.layer);
          }
          item.weight = old?.weight ?? 0;
          item.light = old?.light;
          item.aim = old?.aim;
          // A title update or parent scroll can remeasure a stationary
          // slot mid-sweep. Keep its pointer sample so the next frame
          // tracks the hand just as closely as an uninterrupted sweep.
          if (old && old.center === item.center && old.extent === item.extent && old.grow === item.grow) {
            item.wanted = old.wanted;
          }
          // Adding a running app can change the available lift and how
          // much padding each face lends to the shelf. Carry the actual
          // painted pose across that change, including a mid-slide reversal.
          const slide = settlingSlots.get(item.layer);
          if (!slide || old?.lastLift == null) return;
          item.slide = old.slide?.motion === slide.motion ? old.slide : {
            motion:slide.motion, lift:old.lastLift, shift:old.lastShift / slide.scale,
          };
          sliding.push(item);
        });
      }
      const body = run.closest('.w-chrome-body');
      const bounds = body?.getBoundingClientRect();
      const hasHandle = !!body?.querySelector('[data-edge-handle]');
      const band = vertical && body?.parentElement.matches('.w-layer > .w-col[data-at="center"]')
        ? body.parentElement : surface;
      const host = band === surface ? viewport : band.getBoundingClientRect();
      const start = bounds ? Math.max(0, (vertical ? bounds.top - host.top : bounds.left - host.left) - 4 * scale) : 0;
      const end = bounds ? Math.max(0, (vertical ? host.bottom - bounds.bottom : host.right - bounds.right) - 4 * scale) : 0;
      const stretch = body?.classList.contains('rounded') && run.firstElementChild?.[span] <= run[span];
      const duration = fadeDuration(run);
      // Grow the face, keeping its transparent side padding at rest size.
      // Charging the enlarged padding too makes the magnification slider
      // spend much of its travel on empty space between shortcuts.
      for (const item of items) item.pitch = stretch ? item.extent - item.inset : item.extent;
      const slack = items.reduce((sum, item) => sum + item.inset, 0);
      // Allow for the peak and both shoulders once per layout. The glass
      // underneath can then stay at a constant resolution throughout a sweep.
      const bleed = stretch && body.hasAttribute('data-glass')
        ? Math.ceil(items.reduce((peak,item) => Math.max(peak,item.extent * item.grow), 0) * 2.5 / scale) : 0;
      const split = grips.find(g => g.gap > 0 && g.gap < items.length)?.gap;
      if (split) {
        const left = items[split - 1], right = items[split];
        const span = right.center - left.center;
        const adjacent = items[split - 2] ?? items[split + 1];
        const neighbour = items[split - 2] ? left : right;
        const gap = adjacent ? Math.max(0, Math.abs(neighbour.center - adjacent.center) -
          (neighbour.extent + adjacent.extent) / 2) : 0;
        const pitch = (left.extent + right.extent) / 2 + gap;
        // Keep the mapping monotonic even with an oversized editor handle.
        const extra = Math.min(span - pitch, span / 2);
        if (extra > 0) {
          // The second neighbour also contributes while the pointer
          // crosses the divider. Map both shoulders to the same axis.
          const before = {start:left, span, extra};
          const after = {start:right, span:-span, extra:-extra};
          left.step = right.step = pitch;
          left.bridge = before;
          right.bridge = after;
          if (items[split - 2]) items[split - 2].bridge = before;
          if (items[split + 1]) items[split + 1].bridge = after;
        }
      }
      // A scrolling shelf cannot stretch outside its clip. Let each
      // rising tile borrow inset from up to eight nearby shortcuts,
      // shifting the group inward at the two ends. Cache the
      // budget so a sweep needs no further layout reads.
      let budget = Infinity;
      if (!stretch && body?.classList.contains('rounded') && slack > 0) {
        const count = Math.min(9,items.length);
        for (const item of items) {
          const first = Math.max(0,Math.min(item.index - 4,items.length - count));
          let space = 0;
          for (let i = first; i < first + count; i++) space += items[i].inset;
          budget = Math.min(budget,space);
          item.group = {first,end:first + count,space};
        }
      }
      const local = budget > 0 && Number.isFinite(budget);
      // A jump starts on a painted face that has already moved away
      // from its rest position. Leave a margin inside half the narrowest
      // button for the return trip. Let neighbouring icons rise in a
      // narrower wave rather than taking all the lift from its peak.
      const packed = local || stretch && (split > 0 || run.querySelector('.w-drag-run[data-reorder]'));
      // With a fixed radius, once the shelf runs out of travel the gain
      // below cancels every further increase of the magnification slider.
      // Keep the full shoulders at low zoom, then progressively concentrate
      // the available lift on the target. At 150% leave a little over one
      // tile on each side so crossing a gap still lifts both neighbours.
      const focus = packed ? Math.min(1, peakZoom / 1.5) : 0;
      const support = 1.125 * (1 + (1 - focus) ** 2);
      if (packed) {
        for (const item of items) {
          const i = item.index;
          const neighbour = items[i - 1] ?? items[i + 1];
          if (!neighbour) continue;
          const step = item.step ?? Math.abs(item.center - neighbour.center);
          if (!step || !item.extent || step * 2 < support * item.extent) continue;
          // Keep the original peak and the neighbouring lift at rest
          // centres. The two-pitch curve has weight 1/2 one slot away.
          item.step = step;
          item.shoulder = 2 * falloff(step / (support * item.extent));
        }
      }
      // A divider appearing or disappearing changes the neighbours' lift.
      // The slide already interpolates from the last painted pose. Solve
      // its destination with the new radius immediately, otherwise the old
      // weights change the gain again mid-slide and overshoot on reversal.
      if (geometry && geometry.support !== support) {
        for (const item of items) {
          item.wanted = undefined;
          if (sliding.length && !leaving) item.weight = undefined;
        }
      }
      const travel = packed ? .4 * items.reduce((min, item) =>
        Math.min(min, item.extent - item.inset), Infinity) : Infinity;
      const available = Math.min(start + end, travel);
      const growth = Math.min(available + slack, 2 * travel);
      // Size the wave once at the busiest slot. Otherwise an end tile or
      // a tile beside the divider borrows the missing neighbour's lift,
      // making the peak surge as the pointer crosses the shelf. The curve
      // reaches just over two pitches. Keep the live cap for uneven slots.
      let peakDemand = 0;
      if (stretch || local) {
        for (let i = 0; i < items.length; i++) {
          let demand = 0;
          for (let j = Math.max(0, i - 2); j <= i + 2 && j < items.length; j++) {
            demand += items[j].pitch * liftAt(items[j], items[i].center, support);
          }
          peakDemand = Math.max(peakDemand, demand);
        }
      }
      // Keep the painted clearance constant through a sweep. Slot padding
      // changes near the ends where one shoulder of the wave is missing.
      const density = stretch && slack ? Math.max(0, (Math.min(peakDemand, growth) - available) / slack) : 0;
      // Match native Magnify's hover plate. Fade it out according to the
      // peak the lane can afford, never the first few frames of a lift.
      const capacity = peakDemand ? Math.min(1, (local ? budget : growth) / peakDemand) : 1;
      return {vertical, items, sliding, grips, split, body, hasHandle, laneBox, reversed, available, growth, support, travel, peakDemand, density, capacity,
        balance:geometry?.vertical === vertical ? geometry.balance : undefined,
        start, end,
        stretch, slack, local, budget, bleed, scale, size: body?.[span] * scale, duration};
    }
    // A shell patch replaces inline styles. Reapply a held wave without
    // advancing it or remeasuring the handle under the pointer.
    function applyWave(restore, tracking, moving = false) {
      // Compare with the last paint, never with the previous spring sample.
      // Tiny changes accumulate until visible. Always land exactly at rest.
      const tolerance = moving ? .09 / win.devicePixelRatio : 0;
      const changed = (last, next, span) => restore || (last !== next &&
        (!last || !next || Math.abs(next - last) * span >= tolerance));
      let lighting = false;
      const {body, size, scale, vertical, items, wave:{room,offset,extraSpace,pack}} = geometry;
      if (body) {
        for (const {grip, gap} of geometry.grips) {
          const advance = items[gap]?.start ?? extraSpace;
          grip.style.setProperty('--grip-shift', (offset + advance) / scale + 'px');
        }
        if (geometry.bleed) body.style.setProperty('--dock-bleed', geometry.bleed + 'px');
        if (geometry.hasHandle) body.style.setProperty('--handle-shift', (room ? offset / scale : 0) + 'px');
        body.style.setProperty('--dock-offset', (room ? (extraSpace * .5 + offset) / scale : 0) + 'px');
        body.style.setProperty('--dock-stretch', room ? 1 + extraSpace / size : 1);
        run.toggleAttribute('data-wave-room', !!room);
        if (geometry.density) run.style.setProperty('--dock-density', (strength * geometry.density).toFixed(4));
        else run.style.removeProperty('--dock-density');
        if (pack) run.style.setProperty('--dock-pack', pack.toFixed(4));
        else run.style.removeProperty('--dock-pack');
      }
      // Recede with the painted face so the overflow cue never washes
      // out a raised icon. Keep the other edge and the scroll position.
      const {local, laneBox, reversed} = geometry;
      const low = vertical ? laneBox.top : laneBox.left;
      const high = vertical ? laneBox.bottom : laneBox.right;
      let near = 24, far = 24;
      for (const item of items) {
        const {layer, lift, extent, advance, center, trackLight} = item;
        const shift = offset + advance;
        if (local && lift > 0) {
          const half = extent * (1 + lift) / 2;
          const floor = Math.max(4, 24 - 80 * lift);
          near = Math.min(near, Math.max(floor, (center + shift - half - low) / scale));
          far = Math.min(far, Math.max(floor, (high - center - shift - half) / scale));
        }
        // Most icons in a long run only slide. Leave the resting face and
        // its descendants alone when the pointer moves over a distant app.
        if (restore || item.lastPack !== item.pack) {
          if (item.pack) layer.style.setProperty('--dock-pack',item.pack.toFixed(4));
          else layer.style.removeProperty('--dock-pack');
          item.lastPack = item.pack;
        }
        if (changed(item.lastShift, shift, 1)) {
          if (geometry.local && !shift) layer.style.removeProperty('--dock-shift');
          else {
            const percent = extent ? shift / extent * 100 : 0;
            layer.style.setProperty('--dock-shift', percent.toFixed(3) + '%');
          }
          item.lastShift = shift;
        }
        if (changed(item.lastLift, lift, extent)) {
          if (geometry.local && !lift) layer.style.removeProperty('--dock-lift');
          else layer.style.setProperty('--dock-lift', lift.toFixed(4));
          item.lastLift = lift;
        }
        if (restore) {
          if (item.light != null) light(layer, vertical, item.light);
        } else if (lit && trackLight && lift > 0) {
          const delta = (axis - center - shift) / (extent * (1 + lift));
          if (trackShoulder(item, layer, vertical, delta, tracking)) lighting = true;
        } else if (item.light != null) {
          // Freeze the outgoing reflection. On re-entry ease from its
          // painted position until the tile has actually reached rest.
          item.aim = undefined;
          if (!lift) item.light = undefined;
        }
      }
      fadeLimit('--dock-start-limit', reversed ? far : near);
      fadeLimit('--dock-end-limit', reversed ? near : far);
      return lighting;
    }
    function fadeLimit(key, limit) {
      if (limit < 24) run.style.setProperty(key, limit.toFixed(1) + 'px');
      else run.style.removeProperty(key);
    }
    // Move small steps directly with the hand. For a fast crossing,
    // spend the remaining distance on the same clock as the wave.
    function trackShoulder(slot, layer, vertical, delta, tracking) {
      const goal = Math.max(-.5, Math.min(.5, delta));
      let offset = (slot.light ?? goal) - goal;
      if (goal !== slot.aim) {
        // A moving face changes the aim even under a still pointer.
        // Carry just that step without accelerating an earlier jump.
        const step = goal - (slot.aim ?? goal);
        offset += directStep(step, -offset, Math.abs(step));
        slot.aim = goal;
      }
      offset *= tracking;
      const next = Math.abs(offset) < .003 ? goal : goal + offset;
      if (next !== slot.light) light(layer, vertical, next);
      slot.light = next;
      return next !== goal;
    }
    function light(layer, vertical, position) {
      layer.style.setProperty('--dock-light', vertical
        ? '16% ' + (38 + 56 * position).toFixed(1) + '%'
        : (50 + 68 * position).toFixed(1) + '% 0%');
    }
    // Fixed taskbars only need the slot under the pointer. Keep the last
    // highlight in place as the face settles, just like a returning wave.
    function lightFixed(dt) {
      const tile = raised;
      if (!lit || !pointer || !tile || !run.contains(tile)) return;
      if (fixedSlot?.tile !== tile) {
        const prior = fadingLights.get(tile);
        fadingLights.delete(tile);
        fixedSlot = {tile, rect:tile.getBoundingClientRect(), vertical:tile.classList.contains('vertical'),
          duration:fadeDuration(run), light:prior?.until > win.performance.now() ? prior.light : undefined};
      }
      const {rect, vertical} = fixedSlot;
      const extent = vertical ? rect.height : rect.width;
      if (!extent) return;
      const along = vertical ? pointer.y - rect.top : pointer.x - rect.left;
      const delta = pointer.layer ? 0 : along / extent - .5;
      const tracking = fixedSlot.duration ? Math.exp(-dt * 9 / fixedSlot.duration) : 0;
      return trackShoulder(fixedSlot, tile.parentElement, vertical, delta, tracking);
    }
    function borrow({first,end,space}, extra) {
      const share = extra / space;
      for (let i = first; i < end; i++) geometry.items[i].pack += share;
    }
    function paint(now) {
      frame = null;
      if (!surface.contains(run) || reduced.matches) return stop();
      if (fixed) {
        const dt = Math.max(1, now - lastTime);
        lastTime = Math.max(lastTime, now);
        if (lightFixed(dt)) schedule();
        else lastTime = null;
        return;
      }
      if (!geometry || geometry.stale) {
        geometry = measure();
        raise(raised);
      } else if (geometry.scrolled) followStrip();
      if (!geometry) return stop();
      const {vertical, items, start, end, stretch, slack, size, duration} = geometry;
      // One time-based response for the shelf, grip, running marks and icons.
      // Tracking is faster than the initial lift. Reverse in place on re-entry.
      // Input can arrive after the frame timestamp. Never wind the clock
      // back and charge the next frame for time before that input.
      const dt = Math.max(1, now - lastTime);
      lastTime = Math.max(lastTime, now);
      const goal = leaving ? 0 : 1;
      // Resolve focus against the resting layer on every layout change. Browser
      // focus scrolling and live dock edits can both move it under the wave.
      const aim = pointer?.layer ? items.find(item => item.layer === pointer.layer)?.center
        : pointer ? (vertical ? pointer.y : pointer.x) : axis;
      if (aim == null) return stop();
      // Ease each face independently on the way to its new size.
      // An End key or a fast reversal must never lift all the apps in between.
      // Sample once per frame irrespective of the number of tiles.
      const tracking = duration ? Math.exp(-dt * 9 / duration) : 0;
      const travel = axis != null && pointer && !pointer.layer && strength > 0
        ? Math.abs(aim - axis) : 0;
      axis = aim;
      // Keep the light and caption at the real pointer. Only the wave
      // uses the correction captured on entry to a displaced face.
      const peak = axis + (pointer?.bias ?? 0);
      // Solve one critically damped spring for the whole shelf. A reversal
      // starts at the painted height without coasting away from the pointer.
      // Integrate elapsed time exactly so faster displays see the same arc.
      if (velocity * (goal - strength) < 0) velocity = 0;
      if (duration && strength !== goal) {
        const rate = 7 / duration;
        const decay = Math.exp(-rate * dt);
        const distance = strength - goal;
        const slope = velocity + rate * distance;
        strength = goal + (distance + slope * dt) * decay;
        velocity = (velocity - rate * slope * dt) * decay;
      }
      if (!duration || Math.abs(strength - goal) < .003) {
        strength = goal;
        velocity = 0;
      }
      if (leaving && !strength) return stop();
      let requested = 0, moving = false;
      for (const item of items) {
        if (geometry.local) item.pack = 0;
        // On exit shrink the wave that was actually painted. Continuing
        // toward the last sample can lift a new tile after the hand has left.
        if (leaving) {
          item.trackLight = false;
          item.weight ??= 0;
          requested += item.pitch * item.weight;
          continue;
        }
        const wanted = liftAt(item, peak, geometry.support, pointer?.skew);
        // Keep the highlight in place while an outgoing face settles.
        // A jump to a distant tile must not swing its light across the icon.
        item.trackLight = wanted > 0;
        // Match Magnify::follow. Carry a small pointer step into this
        // frame even when the event arrived just before paint. Ease large
        // jumps and never spend motion left over from an earlier jump.
        let weight = item.weight ?? wanted;
        // Both sides of a handoff follow the same pointer distance,
        // including the first and last step through zero lift.
        const sweeping = travel > 0 && travel < item.extent / 2 && item.wanted != null;
        if (!pointer?.jumping && wanted !== item.wanted && (sweeping || (wanted > 0 && item.wanted > 0))) {
          const step = wanted - item.wanted;
          const left = wanted - weight;
          weight += directStep(step, left, sweeping ? travel / item.extent : Math.abs(step) / item.grow);
        }
        item.wanted = wanted;
        const remaining = (weight - wanted) * tracking;
        item.weight = Math.abs(remaining) < .0003 ? wanted : wanted + remaining;
        if (item.weight !== wanted) moving = true;
        requested += item.pitch * item.weight;
      }
      // A shelf that fits at rest must still fit at full lift. Spend the
      // empty inset around buttons before limiting growth. Never shrink a
      // button or take space from the grip or a live preview.
      const room = stretch && size && requested > 0;
      const limit = geometry.local ? geometry.budget : geometry.growth;
      const gain = room || (geometry.local && requested > 0) ? Math.min(1, limit / Math.max(requested, geometry.peakDemand)) : 1;
      const squeeze = room && slack ? Math.min(1, Math.max(0, (requested * gain - geometry.available) / slack)) : 0;
      // Repay each lift within its own group, even when two distant
      // peaks cross-fade. All slots beyond the group stay at rest.
      if (geometry.local) {
        for (const item of items) {
          if (!item.weight || !item.group.space) continue;
          // At a scroll boundary borrow from the visible side. Blend
          // continuously as the lane rolls beneath a stationary pointer.
          const {laneBox} = geometry;
          const before = item.center - (vertical ? laneBox.top : laneBox.left);
          const after = (vertical ? laneBox.bottom : laneBox.right) - item.center;
          const inward = falloff(Math.min(before, after) / (2 * item.extent));
          const extra = strength * gain * item.extent * item.weight;
          borrow(item.group, extra * (1 - inward));
          if (inward) {
            const index = Math.max(0, Math.min(items.length - 1, item.index + (before < after ? 4 : -4)));
            borrow(items[index].group, extra * inward);
          }
        }
      }
      let extraSpace = 0, tracked;
      for (const item of items) {
        item.lift = item.weight * strength * gain;
        item.arrival = leaving ? item.lift : item.wanted * strength * gain;
        const extra = item.pitch * item.lift - (item.pack + strength * squeeze) * item.inset;
        item.start = extraSpace;
        item.advance = extraSpace + extra / 2;
        if (item.button === (hintFrame ? target : shownTarget)) tracked = item;
        extraSpace += extra;
        if (geometry.local && Math.abs(extraSpace) < 1e-8) extraSpace = 0;
      }
      // At either end grow inward so the first and last targets stay
      // reachable in a scrolling lane. Keep the middle of the run centred.
      const edge = item => Math.max(0, 1 - Math.abs(peak - item.center) / Math.max(1, item.extent));
      const desired = leaving ? (geometry.balance ?? .5)
        : (1 - edge(items[0]) + edge(items.at(-1))) / 2;
      const drift = ((geometry.balance ?? desired) - desired) * tracking;
      geometry.balance = Math.abs(drift) < .0003 ? desired : desired + drift;
      if (!room && !geometry.local && geometry.balance !== desired) moving = true;
      const balance = room && extraSpace > 0
        ? Math.min(start / extraSpace, Math.max(0.5, 1 - end / extraSpace))
        : geometry.balance;
      let offset = -extraSpace * balance;
      // A divider between pinned and running apps can travel farther than
      // half a slot. Keep it clear of both resting centres on a fast jump,
      // spending only the space the floating shelf actually has.
      if (room && geometry.split > 0) {
        const before = items[geometry.split].start;
        const limit = geometry.travel;
        const gripShift = Math.max(-limit, Math.min(limit, offset + before));
        offset = Math.max(-start, Math.min(end - extraSpace, gripShift - before));
      }
      // Ease only the difference introduced by repacking. New pointer
      // movement still reaches the face on the very next frame.
      for (let i = geometry.sliding.length - 1; i >= 0; i--) {
        const item = geometry.sliding[i];
        const slide = item.slide;
        const left = 1 - (slide.motion.effect.getComputedTiming().progress ?? 1);
        if (!left || !strength) {
          item.slide = null;
          geometry.sliding.splice(i, 1);
          continue;
        }
        slide.delta ??= {lift:slide.lift - item.lift, shift:slide.shift - offset - item.advance, strength};
        const remaining = left * Math.min(1, strength / slide.delta.strength);
        item.lift = Math.max(0, item.lift + slide.delta.lift * remaining);
        item.advance += slide.delta.shift * remaining;
        moving = true;
      }
      // The previous button can slide clear of the pointer before another
      // boundary event arrives. Transfer its label with the moving faces.
      if (tracked && tracked.button === target && pointer && !pointer.layer && hint.isConnected) {
        const covers = item => {
          const slot = paintedSlot(item);
          return Math.abs((axis - slot.center) / slot.zoom - offset - item.advance) <= (item.extent + item.pitch * item.lift) / 2;
        };
        if (!covers(tracked)) {
          const next = items.find(covers);
          if (next?.button) {
            offerHint({target:next.button});
            if (target === next.button) tracked = next;
          }
        }
      }
      // A moving face can claim the pointer during this very frame. Commit
      // its name and anchor together before writing the new transforms.
      if (active === wave && hint.isConnected && tracked && hintFrame) {
        win.cancelAnimationFrame(hintFrame);
        hintFrame = null;
        renderHint(tracked, offset);
      } else if (active === wave && hint.isConnected && !hintFrame) placeHint(tracked, offset);
      geometry.wave = {room, offset, extraSpace, pack: strength * squeeze};
      if (applyWave(false, tracking, moving || strength !== goal)) moving = true;
      followDock(run);
      if (strength !== goal || moving) schedule();
      else {
        lastTime = null;
        // Hit testing after writing transforms forces synchronous layout.
        // Check only once the pointer rests, against the next painted frame.
        if (pointer && !pointer.layer && (pointer.handoff || target)) {
          restFrame = win.requestAnimationFrame(resolveHover);
        }
        // Small steps can settle in a single frame. A pointer caption
        // already placed with its face needs no second layout measurement.
        if (hint.isConnected && target === shownTarget && (keyboard || !tracked)) {
          hintFrame ??= win.requestAnimationFrame(showHint);
        }
      }
    }
    function refreshLane() {
      if (!surface.contains(run)) return stop();
      const nowFixed = !run.querySelector('.w-magnify:not([data-fixed])');
      if (nowFixed && leaving) return stop();
      if (nowFixed && !fixed) resetWave();
      fixed = nowFixed;
      if (raised) raise(run.contains(raised) && raised.matches(appFace) ? raised : null);
      observer.observe(run);
      observer.observe(surface);
      if (!fixed) {
        if (geometry?.wave && (!pointer || pressed != null)) applyWave(true);
        if (run.firstElementChild) observer.observe(run.firstElementChild);
      }
      invalidate();
    }
    function scroll(node) {
      if (node === run && geometry && !geometry.stale) {
        geometry.scrolled = true;
        // scrollend can precede the animation frame reading the final offset.
        geometry.revealing = rolling?.lane === run ? rolling.pointer : null;
        if (pointer && geometry.revealing !== pointer) pointer.bias = pointer.skew = 0;
        if (pointer) schedule();
      } else if (node.contains(run)) invalidate();
    }
    // Match the native dock's jump correction. Read the last painted
    // shift once, never chase the transforms produced by the correction.
    function aimJump(event, next) {
      if (pointer?.layer || !geometry?.wave || geometry.scrolled || geometry.stale) return;
      const at = geometry.vertical ? event.clientY : event.clientX;
      // On re-entry the pointer history is gone but the tiles are still
      // settling. Aim at the painted face as for a fresh jump, without
      // carrying a correction from the previous visit.
      let distance = Infinity;
      if (pointer) {
        distance = Math.abs(at - (geometry.vertical ? pointer.y : pointer.x));
        const remaining = (value = 0) => Math.sign(value) * Math.max(0, Math.abs(value) - distance);
        next.bias = remaining(pointer.bias);
        next.skew = remaining(pointer.skew);
        if (distance <= 6) return;
      } else if (!leaving) return;
      const button = event.target.closest?.(shortcut);
      const item = button && geometry.items.find(tile => tile.button === button);
      if (!item?.grow || distance < item.extent / 2) return;
      const shift = item.lastShift;
      const delta = at - item.center - shift;
      // A raised slot also receives events in its transparent gutter.
      // Only catch the visible face, so crossing the gap remains fluid.
      const face = (item.extent - item.inset) * (1 + item.lastLift);
      if (delta * shift <= 0 || Math.abs(delta) > face / 2) return;
      const overhang = Math.max(0, Math.abs(at - item.center) - item.extent / 2);
      next.bias = item.center - at;
      next.jumping = overhang > 0;
      next.skew = -Math.sign(shift) * Math.min(.65 * item.extent, 2 * Math.min(overhang, Math.abs(delta)));
    }
    function crossingDivider(event, grip) {
      // Let a sweep through the gap transfer lift between neighbours.
      // A jump onto the handle is aiming to resize: keep its hit box still.
      // A scrolling shelf pays for lift with neighbouring padding. It has
      // no room to stretch, but the wave still moves across its divider.
      if (!pointer || pointer.layer || !geometry?.wave || geometry.stale) return false;
      if (!geometry.wave.room && !geometry.local) return false;
      const {vertical, items, grips, split} = geometry;
      if (!split || !grips.some(g => g.grip === grip && g.gap === split)) return false;
      const step = vertical ? event.clientY - pointer.y : event.clientX - pointer.x;
      return Math.abs(step) < items[split].extent / 4;
    }
    function track(event, fresh) {
      const hit = event.target.closest?.(appFace);
      if (raised !== hit) raise(hit);
      const grip = event.target.closest?.('.w-drawing[data-drag-start]');
      if (grip && !crossingDivider(event, grip)) {
        // Keep end handles and direct hits under the hand.
        cancelRest();
        if (frame) win.cancelAnimationFrame(frame);
        frame = pointer = lastTime = null;
        leaving = false;
        if (fresh) refreshLane();
        return;
      }
      // Crossing the thickness of a stationary dock changes the hit label
      // but not the wave. Leave the settled transforms alone.
      if (event.type === 'pointermove' && pointer && !pointer.layer && !frame &&
          geometry && !geometry.stale && (geometry.vertical ? event.clientY : event.clientX) === axis) {
        // Scroll and gutter hit tests still need the latest point.
        pointer.id = event.pointerId;
        pointer.x = event.clientX;
        pointer.y = event.clientY;
        return;
      }
      if (event.type === 'focusin') pointer = {layer:event.target.closest('.w-layer')};
      else {
        const next = {id:event.pointerId, x:event.clientX, y:event.clientY, handoff:pointer?.handoff};
        aimJump(event, next);
        pointer = next;
      }
      setLeaving(false);
      if (fresh) refreshLane();
      if (fixed) {
        if (lit && raised) schedule();
      } else if (!fresh) schedule();
    }
    // The next frame can move a different icon under a stationary pointer.
    // Hold the entire lane where it was hit. Keep native click cancellation
    // and let the reorder gesture take over if the pointer actually moves.
    function hold(event) {
      if (fixed || pressed != null || event.button !== 0 || !event.isPrimary ||
          !event.target.closest?.('.w-magnify, .w-drawing[data-drag-start]') || !run.contains(event.target)) return;
      pressed = event.pointerId;
      cancelRest();
      if (frame) win.cancelAnimationFrame(frame);
      frame = lastTime = null;
    }
    function release(event) {
      if (pressed == null || pressed !== event.pointerId || (event.type !== 'pointercancel' && event.button !== 0)) return;
      pressed = null;
      if (event.type === 'pointercancel' || event.pointerType === 'touch' || !event.composedPath().includes(run)) leave();
      else move(event);
    }
    const wave = {
      run, track, leave, loseFocus, stop, refreshLane, scroll, hold, release,
      get geometry() { return geometry; },
      get pointer() { return pointer; },
      get fixed() { return fixed; },
      get pressed() { return pressed; },
    };
    return wave;
  }
  function stop() {
    for (const wave of waves.values()) wave.stop();
  }
  // A live view can redraw for an unread count or a clock tick. Respect
  // manual scrolling until a different item becomes the requested one.
  const kept = new WeakMap();
  function refresh(hasDeparture) {
    observeLanes();
    // The menu lives inside the lane, but crossing its rows must not
    // make the shortcuts underneath it follow the pointer.
    const menu = surface.querySelector('.w-layer > .w-magnify ~ .w-ctx-popup');
    if (menu !== shortcutMenu) {
      shortcutMenu = menu;
      if (menu) {
        hideHint();
        active?.leave();
      } else resumeHover = true;
    }
    const destinations = hasDeparture && new Set([...surface.querySelectorAll('[data-flight-to]')]
      .map(frame => frame.dataset.flightTo));
    for (const lane of surface.querySelectorAll('.w-chrome-body .w-scroll.strip[data-keep]')) {
      const name = lane.dataset.keep;
      const previous = kept.get(lane);
      if (previous?.name === name && previous.tile.dataset.keep === name && lane.contains(previous.tile)) continue;
      const tile = [...lane.querySelectorAll('.w-magnify[data-keep]')].find(item => item.dataset.keep === name);
      if (!tile) { kept.delete(lane); continue; }
      kept.set(lane, {name, tile});
      // Minimize also activates the window underneath. Its shortcut must
      // not pull the shelf away from the window that's landing there.
      if (destinations && [...lane.querySelectorAll('[data-landing]')].some(el => destinations.has(el.dataset.landing))) continue;
      revealDockTile(tile, reduced.matches || win.document.hidden);
    }
    if (target && !surface.contains(target)) hideHint();
    if (target?.title) {
      restoreTitle = target.title;
      target.removeAttribute('title');
    }
    if (sizing && target && !hintFrame) renderHint();
    else if (hint.isConnected) hintFrame ??= win.requestAnimationFrame(showHint);
    // Recheck the slot positions after a live editor change.
    for (const wave of waves.values()) wave.refreshLane();
  }
  function move(event) {
    if (shortcutMenu) return;
    if (event.target.closest?.('[data-sorting]')) return;
    if (reduced.matches) return stop();
    if (event.pointerType === 'touch') return;
    const next = laneOf(event.target);
    if (!next) return active?.leave();
    if (next === active?.run) return active.track(event, false);
    if (active?.pressed != null) return;
    active?.leave();
    // A returning lane still observes its anchors. Reuse them on reversal
    // without synchronously measuring every tile after the last frame.
    const returning = waves.get(next);
    if (!returning && !next.querySelector('.w-magnify')) return;
    active = returning ?? createWave(next);
    if (!returning) waves.set(next, active);
    active.track(event, !returning);
  }
  function hold(event) {
    // Touch sends pointerover before down. Snapping back there can put
    // another app under the finger when the browser hit-tests the click.
    // Freeze even a returning shelf, then ease it home on release.
    if (event.pointerType === 'touch' && event.isPrimary && active?.pressed == null) {
      if (target) hideHint();
      // Hybrid browsers keep :hover after the finger leaves. Suppress
      // the stationary plate until a pointing device actually moves.
      surface.toggleAttribute('data-dock-touch', true);
      // A mouse can resume on the same button without another pointerover,
      // even with reduced motion where only the caption was visible.
      resumeHover = true;
      if (!waves.size) return;
      const touched = event.target.closest?.('.w-magnify') ? waves.get(laneOf(event.target)) : null;
      // A fixed taskbar lifts only artwork. Its hit boxes stay put and
      // there is no captured wave to release at the end of a tap.
      const held = touched?.fixed ? null : touched ?? null;
      if (active !== held) active?.leave();
      active = held;
    }
    active?.hold(event);
  }
  function release(event) {
    active?.release(event);
  }
  // Pen and mouse can both be primary. A cancellation (and the pointerout
  // that follows it) belongs to one device, never to the entire surface.
  function otherPointer(event) {
    const owner = active?.pressed ?? active?.pointer?.id;
    return owner != null && owner !== event.pointerId;
  }
  function cancel(event) {
    if (otherPointer(event)) return;
    if (active?.pressed != null) active.release(event);
    else if (active?.pointer?.id === event.pointerId) active.leave();
    if (!keyboard && event.composedPath().includes(surface)) hideHint();
  }
  surface.addEventListener('pointerdown', hold);
  win.addEventListener('pointerup', release, true);
  win.addEventListener('pointercancel', cancel, true);
  // The launch belongs to the artwork. Moving the button itself makes
  // a second click miss and nudges the target of a restore in flight.
  const launches = new Map();
  function cancelLaunches() {
    for (const parts of launches.values()) for (const motion of parts) motion.cancel();
    launches.clear();
  }
  reduced.addEventListener('change', cancelLaunches);
  surface.addEventListener('click', event => {
    const tile = event.target.closest?.('.w-magnify.tiled > button:enabled')?.parentElement;
    if (!tile) return;
    if (target?.parentElement === tile) hideHint();
    if (reduced.matches) return;
    const edge = tile.closest('.w-chrome-body')?.dataset.edge;
    if (!edge) return;
    // The eased progress is the visible fraction of travel. Sampling the
    // animation avoids a layout read, even on a magnified or sliding dock.
    const prior = launches.get(tile);
    const height = prior?.[0].effect.getComputedTiming().progress ?? 0;
    if (prior) for (const motion of prior) motion.cancel();
    const restore = tile.hasAttribute('data-landing');
    const travel = tile.hasAttribute('data-fixed') ? 2 : 4;
    const sign = edge === 'top' || edge === 'leading' ? 1 : -1;
    const side = edge === 'leading' || edge === 'trailing';
    const peak = (sign * travel) + 'px';
    const frames = restore ? {scale:['1', '1.09']}
      : {translate:['0px 0px', side ? peak + ' 0px' : '0px ' + peak]};
    const parts = animateDockArt(tile, frames, {
      duration:restore ? 210 : 290, composite:'add', easing:height ? launchCurve(height) : firstLaunch,
    });
    launches.set(tile, parts);
    const plate = parts[0];
    plate.onfinish = plate.oncancel = () => {
      if (launches.get(tile) === parts) launches.delete(tile);
    };
  });
  surface.addEventListener('pointerover', event => {
    if (!lostFocus && active?.pressed == null && !active?.pointer?.layer) move(event);
  });
  function suspend(event) {
    // Hidden tabs may never receive a final animation frame. A visible
    // window losing focus can still settle from the last painted frame.
    if (event.type === 'visibilitychange' && !win.document.hidden) return;
    lostFocus = resumeHover = true;
    interrupt();
    if (win.document.hidden || reduced.matches) {
      hideHint();
      stop();
      cancelLaunches();
    } else {
      if (!target || sizing || keyboard) hideHint();
      else exitHint({type:'pointerout', relatedTarget:null});
      active?.loseFocus();
    }
  }
  function motionChanged() {
    stopGlide();
    if (reduced.matches) stop();
    // The resting face has a different edge. Restore a keyboard lift
    // only while its label is still owned by the focused shortcut.
    else if (keyboard && !sizing && target && target === surface.ownerDocument.activeElement) {
      move({type:'focusin', target});
    }
    repositionHint();
    resumeHover = !active;
  }
  surface.addEventListener('pointermove', event => {
    if (event.pointerType === 'touch' || active?.pressed != null) return;
    // A deliberate sweep can spend several frames between the shortcuts
    // on either side of the divider. Only start fading when motion stops.
    // Pointerover from the wave itself must not prolong the crossing.
    if (shownTarget && target && !keyboard && !sizing && !event.buttons && !hint.hasAttribute('data-leaving')) {
      if (hint.hasAttribute('data-gap')) {
        const lane = laneOf(target);
        if (lane?.contains(event.target)) crossGutter(lane, true);
      } else if (shownTarget !== target && target.contains(event.target) && target.matches(dockGrip)) {
        win.clearTimeout(delay);
        delay = win.setTimeout(showHint, gripDwell);
      }
    }
    // The shrinking dock itself can cause pointerover while another
    // window owns focus. Resume only on real movement over the surface.
    lostFocus = false;
    if (resumeHover) surface.removeAttribute('data-dock-touch');
    if (active || revealDelay != null) offerReveal(event);
    const resume = resumeHover && !active?.pointer;
    resumeHover = false;
    // Reduced motion has no wave to hold keyboard ownership. A scroll
    // under a stationary mouse must not take it, but actual movement can.
    if (!active && keyboard && target) {
      hideHint();
      offerHint(event);
      return move(event);
    }
    if (resume || (!active && target && !reduced.matches && target.matches(shortcut))) {
      if (event.buttons || event.pointerType === 'touch') return;
      offerHint(event);
      return move(event);
    }
    if (!active) return;
    const handoff = active?.pointer?.layer || active.pointer?.handoff;
    if (active?.pointer?.layer) {
      hideHint();
      offerHint(event);
    }
    move(event);
    const pointer = active?.pointer;
    if (handoff && pointer && !pointer.layer && !event.buttons && !target) pointer.handoff = true;
  });
  surface.addEventListener('pointerout', event => {
    if (otherPointer(event)) return;
    if (crossing && !crossing.lane.contains(event.relatedTarget)) crossing = null;
    if (active && !active.pointer?.layer && !active.run.contains(event.relatedTarget)) active.leave();
  });
  reduced.addEventListener('change', motionChanged);
  win.document.addEventListener('visibilitychange', suspend);
  win.addEventListener('blur', suspend);
  return {
    refresh, wheel, resizeGrip,
    rest() { interrupt(); stop(); hideHint(); },
    dispose() {
      stop();
      hideHint();
      interrupt();
      for (const timer of indicators.values()) win.clearTimeout(timer);
      indicators.clear();
      sizes.disconnect();
      touch.removeEventListener('change', observeLanes);
      reduced.removeEventListener('change', interrupt);
      surface.removeEventListener('pointerdown', hold);
      win.removeEventListener('pointerup', release, true);
      win.removeEventListener('pointercancel', cancel, true);
      win.document.removeEventListener('visibilitychange', suspend);
      win.removeEventListener('resize', repositionHint);
      reduced.removeEventListener('change', motionChanged);
      shine.removeEventListener('change', shineChanged);
      bounds.disconnect();
      surface.removeAttribute('data-dock-touch');
      reduced.removeEventListener('change', cancelLaunches);
      cancelLaunches();
      win.removeEventListener('blur', suspend);
    },
  };
}

// Keep overlapping rows under the reader when an estimated spacer becomes
// measured content. A scroll thumb can also land deep inside either spacer.
function pageHistory(list, pane, send) {
  const count = Number(list.dataset.rowCount);
  const total = Number(list.dataset.rowTotal);
  if (!count || count >= total) return;
  const start = Number(list.dataset.rowStart);
  const view = pane.getBoundingClientRect();
  const first = list.firstElementChild, last = list.lastElementChild;
  const top = first?.dataset.vlistSpacer === 'top' && first.getBoundingClientRect();
  const bottom = last?.dataset.vlistSpacer === 'bottom' && last.getBoundingClientRect();
  const margin = view.height / 2;
  let index;
  if (top && top.bottom > view.top - margin) {
    index = Math.floor(start * Math.max(0, Math.min(1, (view.top - top.top) / top.height)));
  } else if (bottom && bottom.top < view.bottom + margin) {
    const end = start + count;
    index = end + Math.floor((total - end) * Math.max(0, Math.min(1, (view.bottom - bottom.top) / bottom.height)));
  } else return;

  const next = Math.max(0, Math.min(total - count, index - Math.floor(count / 2)));
  if (next === start) return;
  const rows = list.querySelectorAll(':scope > .w-list-item');
  // Rows are in reading order. Bound geometry reads even when only the
  // final message is visible, without assuming equal message heights.
  let lo = 0, hi = rows.length;
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2);
    if (rows[mid].getBoundingClientRect().bottom <= view.top) lo = mid + 1;
    else hi = mid;
  }
  const anchor = rows[lo];
  const before = anchor?.getBoundingClientRect().top;
  const atStart = next === 0 && pane.scrollTop <= 0;
  send({kind:'history', key:list.dataset.k, start:next});
  if (!list.isConnected || Number(list.dataset.rowStart) === start) return;
  // At the very start keep the date and padding above the first message.
  // Aligning that row to the viewport would move the thumb off the end.
  if (atStart && Number(list.dataset.rowStart) === 0) {
    pane.scrollTop = 0;
  } else if (anchor?.isConnected && before < view.bottom) {
    pane.scrollTop += anchor.getBoundingClientRect().top - before;
  } else {
    const loaded = list.querySelectorAll(':scope > .w-list-item');
    const row = loaded[Math.min(loaded.length - 1, index - Number(list.dataset.rowStart))];
    if (row) pane.scrollTop += row.getBoundingClientRect().top - view.top;
  }
}

// Read only records requested by invoked(id). One scheduler per open view, no
// polling after completion, and no workspace payloads retained by the scheduler.
function followInvocations(doc, client, mod, handle, paint) {
  const workspace = client.workspace;
  const keys = new Map(), due = new Map(), misses = new Map();
  let epoch = 0, timer, busy = false, stopped = false, queued = false;

  function apply(batch) {
    const result = JSON.parse(mod.web_set_invocations(handle, workspace, JSON.stringify(batch)));
    if (result.ok && typeof result.body === 'string') paint(result.body, {preserveInputValue:true});
  }

  function reset(stop) {
    ++epoch;
    clearTimeout(timer);
    busy = false;
    keys.clear();
    due.clear();
    misses.clear();
    stopped = stop;
    apply(null);
    if (!stop) refresh();
  }

  function refresh() {
    if (stopped || queued || doc.hidden) return;
    queued = true;
    queueMicrotask(() => {
      queued = false;
      if (stopped || doc.hidden) return;
      if (workspace !== client.workspace) return reset(true);
      const {reads} = JSON.parse(mod.web_invocation_reads(handle));
      for (const [address,id] of Object.entries(reads ?? {})) {
        if (keys.has(address)) continue;
        keys.set(address, id);
        due.set(id, 0);
      }
      schedule();
    });
  }

  function schedule() {
    clearTimeout(timer);
    if (stopped || busy || doc.hidden || !due.size) return;
    let next = Infinity;
    for (const time of due.values()) {
      next = Math.min(time, next);
      if (next === 0) break;
    }
    timer = setTimeout(poll, Math.max(0, next - Date.now()));
  }

  async function poll() {
    if (stopped || doc.hidden) return;
    if (workspace !== client.workspace) return reset(true);
    const current = epoch, now = Date.now(), ids = [];
    for (const [id,time] of due) {
      if (time > now) continue;
      due.delete(id);
      ids.push(id);
      if (ids.length === 6) break;
    }
    busy = true;
    const batch = Object.create(null);
    await Promise.all(ids.map(async id => {
      let value = null, retry = false;
      try {
        const response = await client.read('tilo.invocations', id, {throwOnError:true, noDedupe:true});
        const record = response?.records?.[0];
        if (!record?.absent && record?.value?.status) value = record.value;
        // A message may arrive before its turn. Missing history must not
        // generate permanent background traffic.
        retry = !value && (misses.get(id) ?? 0) < 3;
        if (retry) misses.set(id, (misses.get(id) ?? 0) + 1);
      } catch (error) {
        retry = !isAuthoritativeAccessRefusal(error);
      }
      if (current !== epoch || workspace !== client.workspace) return;
      if (!value) {
        // Clear even if another request in this batch is still pending.
        apply({[id]:null});
        if (retry) due.set(id, Date.now() + 5000);
        return;
      }
      misses.delete(id);
      if (value.status === 'running' || value.status === 'waiting') {
        due.set(id, Date.now() + 1000);
        if (value.started_ms > 0) {
          const elapsed = Math.max(0, Math.floor((Date.now() - value.started_ms) / 1000));
          value = {...value, duration_ms:elapsed * 1000};
        }
      }
      batch[id] = value;
    }));
    if (current !== epoch) return;
    busy = false;
    if (workspace !== client.workspace) return reset(true);
    if (Object.keys(batch).length) apply(batch);
    schedule();
  }

  function visibility() {
    clearTimeout(timer);
    if (!doc.hidden) refresh();
  }
  doc.addEventListener('visibilitychange', visibility);
  refresh();
  return {
    refresh,
    changed(events) {
      if (stopped) return;
      if (workspace !== client.workspace || events.some(e => e?.app === 'workspace/access' && e.reason === 'refused')) {
        reset(true);
      } else if (events.some(e => isHydrationRelevantApp(e?.app))) {
        reset(false);
      } else {
        for (const event of events) {
          if (event?.app !== 'tilo.invocations') continue;
          if (event.record) {
            if ([...keys.values()].includes(event.record)) due.set(event.record, 0);
          } else keys.clear();
          refresh();
        }
      }
    },
    dispose() {
      stopped = true;
      ++epoch;
      clearTimeout(timer);
      doc.removeEventListener('visibilitychange', visibility);
    },
  };
}

// A single native dialog lives outside the reconciled tree. Only a choice
// sends the app's pick event. Closing or losing the originating row sends nothing.
function chooseEmoji(host, trigger, catalogue, pick) {
  const doc = host.ownerDocument;
  const dialog = doc.createElement('dialog');
  dialog.className = 'w-emoji-pane';
  const add = (tag, parent = dialog) => parent.appendChild(doc.createElement(tag));
  const head = add('div');
  const search = add('input', head);
  search.type = 'search';
  const close = add('button', head);
  close.textContent = '×';
  close.onclick = () => dialog.close();
  const filters = add('div');
  const group = add('select', filters);
  const tone = add('select', filters);
  const grid = add('div');
  grid.className = 'w-emoji-grid';
  const name = add('div');
  const preview = add('span', name);
  const caption = add('span', name);
  const read = () => JSON.parse(catalogue(search.value, group.selectedIndex > 0
    ? group.selectedIndex - 1 : undefined, Math.max(0, tone.selectedIndex)));
  const labels = read();
  dialog.setAttribute('aria-label', labels.title);
  search.placeholder = labels.search;
  search.setAttribute('aria-label', labels.search);
  close.setAttribute('aria-label', labels.close);
  group.setAttribute('aria-label', labels.categories);
  tone.setAttribute('aria-label', labels.skin);
  add('option', group).textContent = labels.title;
  for (const [icon, label] of labels.groups) add('option', group).textContent = icon + ' ' + label;
  for (const [glyph, label] of labels.tones) {
    const option = add('option', tone);
    option.textContent = glyph;
    option.setAttribute('aria-label', label);
  }
  function render({choices}) {
    const fragment = doc.createDocumentFragment();
    for (const [glyph, label] of choices) {
      const button = add('button', fragment);
      button.className = 'w-emoji-btn';
      button.textContent = glyph;
      button.setAttribute('aria-label', label);
      button.tabIndex = -1;
    }
    grid.replaceChildren(fragment);
    grid.scrollTop = 0;
    if (grid.firstElementChild) grid.firstElementChild.tabIndex = 0;
    preview.textContent = choices[0]?.[0] ?? '';
    caption.textContent = choices[0]?.[1] ?? labels.empty;
  }
  render(labels);
  search.oninput = () => render(read());
  group.onchange = () => { search.value = ''; render(read()); };
  tone.onchange = () => render(read());
  grid.onfocusin = grid.onpointerover = event => {
    if (!event.target.matches('button')) return;
    preview.textContent = event.target.textContent;
    caption.textContent = event.target.getAttribute('aria-label');
  };
  grid.onclick = event => {
    if (!event.target.matches('button')) return;
    dialog.close();
    pick(event.target.textContent);
  };
  dialog.onkeydown = event => {
    event.stopPropagation();
    if (event.isComposing || event.keyCode === 229) return;
    if (event.target === search && event.key === 'Enter') {
      event.preventDefault();
      if (!event.repeat) grid.firstElementChild?.click();
      return;
    }
    const current = event.target;
    if (!event.key.startsWith('Arrow') || (current !== search && !grid.contains(current))) return;
    if (current === search && event.key !== 'ArrowDown') return;
    const axis = grid.matches(':dir(rtl)') ? -1 : 1;
    const columns = doc.defaultView.getComputedStyle(grid).gridTemplateColumns.split(' ').length;
    const step = {ArrowRight:axis, ArrowLeft:-axis, ArrowDown:columns, ArrowUp:-columns}[event.key];
    if (!step) return;
    event.preventDefault();
    const index = current === search ? 0 : Array.prototype.indexOf.call(grid.children, current) + step;
    const next = grid.children[index];
    if (next) {
      grid.querySelector('[tabindex="0"]').tabIndex = -1;
      next.tabIndex = 0;
      next.focus();
    } else if (index < 0 && event.key === 'ArrowUp') search.focus();
  };
  dialog.onclick = event => {
    if (event.target !== dialog) return;
    const r = dialog.getBoundingClientRect();
    if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) dialog.close();
  };
  dialog.onclose = () => dialog.remove();
  host.appendChild(dialog);
  // Avoid opening the software keyboard over the choices on touch screens.
  const touch = doc.defaultView.matchMedia('(pointer: coarse)').matches;
  (touch ? close : search).autofocus = true;
  dialog.showModal();
  const anchor = trigger.getClientRects().length ? trigger : trigger.closest('.w-msg')?.querySelector('.w-msg-more');
  if (anchor && doc.defaultView.matchMedia('(hover:hover) and (min-width: 640px)').matches) {
    const r = anchor.getBoundingClientRect();
    const clamp = (value, max) => 'clamp(10px, ' + Math.round(value) + 'px, ' + max + ')';
    const top = r.top > dialog.offsetHeight + 18 ? r.top - dialog.offsetHeight - 8 : r.bottom + 8;
    dialog.style.margin = '0';
    dialog.style.left = clamp(r.right - dialog.offsetWidth, '100vw - ' + (dialog.offsetWidth + 10) + 'px');
    dialog.style.top = clamp(top, '100dvh - ' + (dialog.offsetHeight + 10) + 'px');
  }
  return dialog;
}

// A browser checkbox has already flipped when its click arrives (also for Space).
// Only a reading started after the write settled can confirm the saved value.
export function settingSwitches(surface, current, notify) {
  const edits = new Map();
  const writes = new WeakMap();
  const reads = new Map();
  let appearance;
  let closed = false;
  function live(edit) {
    const {input, key, root} = edit;
    return !closed && current(edit) && surface.contains(input) && input.dataset.k === key &&
      input.dataset.record === root && (!edit.range || (input.type === 'range' &&
        input.dataset.a === 'edit' && input.dataset.field === edit.binding && !input.disabled &&
        !input.closest('[inert],[aria-hidden=true]')));
  }
  function owns(edit) {
    return live(edit) && edits.get(edit.input) === edit;
  }
  function paint() {
    for (const [input, edit] of edits) {
      if (!live(edit)) {
        input.removeAttribute('aria-busy');
        if (edit.range) input.removeAttribute('data-unconfirmed');
        else input.indeterminate = false;
        edits.delete(input);
        continue;
      }
      if (edit.range) {
        if (edit.state !== 'confirmed') {
          paintSlider(input, edit.refused ? edit.before : edit.choice);
        }
        input.toggleAttribute('data-unconfirmed', edit.state === 'unknown');
        if (edit.state === 'pending' || edit.state === 'checking') input.setAttribute('aria-busy', 'true');
        else input.removeAttribute('aria-busy');
        continue;
      }
      // A confirmed switch belongs to the renderer again. Its association
      // only lets a later unavailable read show uncertainty instead of off.
      if (edit.state === 'confirmed') continue;
      input.checked = edit.state === 'pending' || edit.state === 'checking' ? edit.choice : edit.before;
      input.indeterminate = edit.state === 'unknown' || edit.state === 'checking';
      if (edit.state === 'pending') input.setAttribute('aria-busy', 'true');
      else input.removeAttribute('aria-busy');
    }
  }
  function activate(input, scope, send, refresh) {
    if (closed || input.disabled || input.closest?.('[inert],[aria-hidden=true]') || !current(scope)) return;
    const {k:key, record:root} = input.dataset;
    const choice = input.checked;
    const old = edits.get(input);
    const before = old && live(old) && old.state !== 'confirmed' ? old.before : !choice;
    // The compiler binds these controls to the page root. Only the emitted
    // setter identifies the field. The serial queue already owns the call.
    const result = send({kind:'toggle', level:input.dataset.lvl || 'root', key, checked:choice});
    if (!result?.ok) {
      if (current(scope) && surface.contains(input)) input.checked = before;
      paint();
      refresh();
      return;
    }
    const calls = result.pressed;
    if (!key || calls?.length !== 1 || typeof choice !== 'boolean') return;
    const call = calls[0];
    const record = call?.resource;
    const setter = /^set-([a-z]+(?:-[a-z]+)*)$/.exec(call?.action);
    if (!['settings/appearance', 'settings/accessibility'].includes(record) ||
        call.app !== 'so.tilo.settings.sections' || !setter || call.argument?.value !== choice) return;
    const field = setter[1].replaceAll('-', '_');
    const edit = {...scope, input, key, root, record, field, before, choice, state:'pending'};
    writes.set(call, edit);
    edits.set(input, edit);
    paint();
  }
  // A range input has already moved. Capture the old renderer value before
  // painting the edit, and its formatted preview immediately afterwards.
  function range(input, scope, calls) {
    const old = edits.get(input);
    const before = old && owns(old) && old.state !== 'confirmed' ? old.before : sliderSnapshot(input);
    const call = calls.length === 1 && calls[0];
    const setter = /^set-([a-z]+(?:-[a-z]+)*)$/.exec(call?.action);
    if (!setter || !input.dataset.k || call.app !== 'so.tilo.settings.sections' ||
        !['settings/appearance','settings/accessibility'].includes(call.resource) ||
        call.argument?.value !== input.valueAsNumber || !call.call_id) return;
    edits.delete(input);
    const edit = {...scope, input, key:input.dataset.k, root:input.dataset.record, binding:input.dataset.field,
      range:true, record:call.resource, field:setter[1].replaceAll('-', '_'), before, state:'pending'};
    writes.set(call, edit);
    return () => {
      if (!live(edit)) return;
      edit.choice = sliderSnapshot(input);
      edits.set(input, edit);
      paint();
    };
  }
  function finish(edit, refused) {
    if (!edit || !owns(edit) || edit.state !== 'pending') return;
    if (edit.range) edit.refused = refused;
    edit.state = refused ? 'refused' : 'checking';
    paint();
  }
  function reading(record, scope) {
    if (closed || (record !== 'settings/appearance' && record !== 'settings/accessibility')) return;
    const waiting = [...edits.values()].filter(e => e.record === record && e.state !== 'pending' && owns(e));
    const receive = (value, publish) => {
      if (reads.get(record) !== receive) return;
      reads.delete(record);
      if (scope && !current(scope)) return;
      if (record === 'settings/appearance' && scope && value) {
        const flags = Object.entries(value).filter(([, flag]) => typeof flag === 'boolean' || Number.isFinite(flag));
        appearance = {scope, flags:Object.fromEntries(flags)};
      }
      const rendered = [];
      let repaint = false;
      for (const edit of waiting) {
        if (!owns(edit)) continue;
        const saved = value?.[edit.field];
        if (edit.range && Number.isFinite(saved) && publish) {
          // An overlay can differ from the last HTML even when the new
          // authoritative body is byte-for-byte identical to it.
          repaint ||= edit.state !== 'confirmed';
          rendered.push([edit, saved]);
          edit.state = 'confirmed';
        } else if (!edit.range && typeof saved === 'boolean') {
          edit.input.checked = saved;
          edit.input.indeterminate = false;
          edit.before = saved;
          edit.state = 'confirmed';
        } else if (edit.state !== 'unknown') {
          edit.state = 'unknown';
          notify(edit);
        }
      }
      const published = publish?.(repaint);
      for (const [edit, saved] of rendered) {
        if (!owns(edit)) continue;
        if (published !== false && edit.input.valueAsNumber === saved) {
          edit.before = edit.choice = sliderSnapshot(edit.input);
          edit.refused = false;
        } else {
          edit.state = 'unknown';
          notify(edit);
        }
      }
      paint();
    };
    reads.set(record, receive);
    return receive;
  }
  // Local theme previews supply only a mode or accent. Keep actual switch
  // readings out of their defaults, without overriding later engine renders.
  function preview(change) {
    const flags = appearance && current(appearance.scope) ? appearance.flags : {};
    return buildAppearanceReading({...flags, ...change});
  }
  function dispose() {
    closed = true;
    reads.clear();
    edits.clear();
    appearance = null;
  }
  return {activate, range, finish, reading, paint, live, owns, preview, dispose, write: call => writes.get(call)};
}

// Find the controls that need a browser adapter in one pass over the
// response. A full scan per absent widget is costly for large collections.
// These are hints only. The adapters still check the actual controls.
const pageMarkers = new RegExp([
  'data-select-value', 'data-panel-dismiss', 'data-positioned', 'data-inspector-requested', 'data-dialogue', 'data-reorder', 'data-centre', 'data-follow-end', 'w-modal-backdrop', 'data-flight-to', 'data-landing',
  'w-path-lines', 'w-table-wrap', 'w-magnify', 'w-block-editor', 'w-nav-head', 'w-view-tabs', 'w-toolbar-spacer', 'w-toolbar',
  'w-window-frame', 'w-tab-strip', 'w-rich-input', 'w-seg-group', 'data-opens-item', 'w-history-jump', 'w-timeline-month', 'w-autocomplete',
  'data-swipe', 'data-tree-toggle', 'w-tree-node', 'aria-checked="mixed"', 'w-board', 'w-map canvas',
  'data-window-picture', 'w-drawing', 'data-in-view', 'data-drop-ev', 'w-drag-source',
  'data-guide-for', 'data-portrait', 'data-medium', 'w-card-body', 'data-swap="choose"',
].join('|'), 'g');

/**
 * Mount a real `.tl` app (e.g. `apps/tl/assistant`, `apps/tl/files`, `apps/tl/notes`,
 * `apps/tl/word-processor`, `apps/tl/chat`, or any of the 60+ apps in `apps/tl/*`)
 * inside `container`, wired live to the workspace `client`.
 */
export function mountTilolangApp({
  container,
  client,
  appDir,
  appId = '',
  appLabel = '',
  dark = true,
  locale = '',
  initialSection = '',
  onToast = () => {},
  onAppId = () => {},
  onFirstView = null,
  onReady = null,
  onSessionAction = null,
  windowBar = null,
  windowSource = null,
  onOpenAnotherApp = null,
  onSplitOpen = null,
  onNoticesChanged = null,
  voiceController = null,
  // An embedded editor is scoped to one package, without the shell's platform
  // readings. The renderer alone reports which detail it is actually showing.
  documentView = null,
}) {
  const doc = container.ownerDocument;
  let disposed = false;
  let handle = null;
  let engine = null;
  let isDark = Boolean(dark);
  let resolvedAppId = appId;
  let watchedApps = new Set(appId ? [appId] : []);
  let pendingSection = String(initialSection || '').trim();
  let lastInviteState = {link: '', ticket: ''};
  let resizeObserver = null;
  let resizeTimer = null;
  let liveWidgetTimer = null;
  let hydrateDebounceTimer = null;
  let editForwardTimer = null;
  let typingDeadline = null;
  // Track only the edit a workspace read could rewind, including a write
  // that settles while the read is still in flight.
  let readingEdits = null;
  // Keep the native field and session out of the action's wire shape.
  const textActions = new WeakMap();
  let pendingEditPressed = [];
  let activity = null, historyFeed = null, actionHints;
  let unsubChanges = null;
  let unsubDurable = null;
  let hydrating = false;
  let hydrateQueued = null;
  let noticeGeneration = 0;
  let hydratePromise = null;
  let lastRenderedHtml = '';
  let replyModels = null;
  let navEpoch = 0;
  let documentReady = false, initialized = false;
  const provisionalMap = new Map();
  const failedProvisionals = new Set();
  const attachedCallTiles = new WeakSet();

  function reportDocument() {
    if (!documentView || !initialized || !documentReady || disposed || handle == null) return;
    let current = null;
    try {
      const result = JSON.parse(engine.mod.web_active_document(handle));
      if (result.ok && result.document?.app === resolvedAppId) current = result.document;
    } catch { /* A renderer that cannot attest this view offers no document. */ }
    documentView.changed(current);
  }

  const recordEditor = 'textarea[data-record], input[data-record]:not(.w-secret > input):is(:not([type]), [type=text], [type=search], [type=tel], [type=url], [type=email])';
  let lastEditorKey = null;

  function activeRecordControl() {
    return surface.querySelector(recordEditor);
  }

  function findRecordControl(recordId, previous = null) {
    const address = toPublishedResourceAddress(resolvedAppId, recordId);
    if (!address) return null;
    let first = null;
    for (const el of surface.querySelectorAll(recordEditor)) {
      if (refusedEntries.has(el)) continue;
      // Chat binds the text to a private draft inside the conversation.
      // Both addresses are explicit, including across a provisional open.
      const conversation = resolvedAppId === 'so.tilo.chat' && el.matches('textarea.w-rich-input[data-submit]')
        ? el.closest('.w-docked[data-record]')?.dataset.record : null;
      if (toPublishedResourceAddress(resolvedAppId, el.dataset.record) !== address
          && toPublishedResourceAddress(resolvedAppId, conversation) !== address) continue;
      if (previous && (el.type !== previous.type || el.dataset.field !== previous.dataset.field
          || (!el.dataset.field && el.dataset.k !== previous.dataset.k))) continue;
      if (doc.activeElement === el) return el;
      if (!first || el.dataset.k === lastEditorKey) first = el;
    }
    return first;
  }

  // The person can still type while the host's new documents arrive.
  // Follow just this provisional editor until the rendered record changes.
  async function hydrateCreated(editor) {
    let draft = null;
    const remember = () => {
      draft = {
        control: editor,
        value: editor.value,
        focused: doc.activeElement === editor,
        selStart: editor.selectionStart,
        selEnd: editor.selectionEnd,
        direction: editor.selectionDirection,
      };
    };
    if (editor) {
      remember();
      editor.addEventListener('input', remember);
      editor.addEventListener('focus', remember);
    }
    try {
      await hydrateFromWorkspace({force: true});
      // Hydration can clear the provisional title without an input event.
      // Keep the last user edit until show_made promotes its exact field.
      if (editor && doc.activeElement === editor && editor.value === draft.value) remember();
      return draft;
    } finally {
      editor?.removeEventListener('input', remember);
      editor?.removeEventListener('focus', remember);
    }
  }

  // A window cannot decide whether the agent may read a new private
  // conversation. Its local write_to can roll back (including the composer's
  // clear) even when the signed workspace accepts the same press.
  const pendingQuestions = new WeakMap();
  let sendFailure;

  // Only the main, window-owned question. Thread and sub-agent drafts
  // have their own resources. Never copy a form, key or message edit.
  function questionField(control) {
    if (disposed || resolvedAppId !== 'so.tilo.assistant' || documentView) return null;
    const selector = 'textarea.w-rich-input[data-submit][data-k][data-a="edit"][data-record^="root-"]:not([data-field])';
    let field = control;
    if (control) {
      if (!control.matches?.(selector) || !surface.contains(control)) return null;
    } else {
      const fields = surface.querySelectorAll(selector);
      if (fields.length !== 1) return null;
      field = fields[0];
    }
    return field && !field.closest('form, .w-modal, .w-msg') && !pendingQuestions.has(field) ? field : null;
  }

  // Signing a browser in and deciding where to keep a model key are
  // separate choices. Only offer other computers belonging to this person.
  let modelComputers;
  async function offerModelComputer(choices) {
    const peer = client.peer;
    if (!peer?.selectModelDevice || documentView) return;
    const session = {peer, person: peer.userPublicKey, workspace: client.workspace};
    try {
      modelComputers ??= Promise.all([
        client.invoke('tilo.workspace', 'list', {}, {resource: 'servers'}),
        localeMessagesSoon(1500, globalThis, locale || undefined),
      ]);
      const [result, messages] = await modelComputers;
      if (!sameSession(session) || !choices.isConnected || choices.querySelector('[data-model-device]')) return;
      const servers = unwrapActionOutput(result)?.servers ?? [];
      const devices = servers.filter(d => !d.removing && (d.here || d.person === session.person));
      if (devices.length < 2) return;
      const label = doc.createElement('label');
      label.className = 'w-row';
      label.dataset.modelDevice = '';
      label.textContent = localized(messages, 'assistant-model-device', 'Models on');
      const select = doc.createElement('select');
      select.className = 'w-select';
      for (const device of devices) {
        const option = doc.createElement('option');
        option.textContent = device.label;
        option.value = device.here ? 'host' : device.device;
        option.selected = peer.modelDevice ? device.device === peer.modelDevice : device.here;
        select.append(option);
      }
      select.addEventListener('change', () => {
        if (!sameSession(session)) return;
        try {
          peer.selectModelDevice(select.value);
          // Keep in-flight calls and their credentials pinned to the original session.
          doc.defaultView.location.reload();
        } catch {
          select.value = peer.modelDevice ?? 'host';
          onToast(localized(messages, 'assistant-device-failed', 'Couldn’t switch computers in this tab.'));
        }
      });
      label.append(select);
      choices.prepend(label);
    } catch (error) {
      modelComputers = null;
      console.warn('Listing model computers failed', error);
    }
  }

  function sameSession({peer, person, workspace}) {
    return !disposed && client.peer === peer && peer.userPublicKey === person
      && client.workspace === workspace && peer.workspace === workspace;
  }

  // A paragraph merge can replace the action object. Read the resulting
  // queue and keep its bound drafts until each corresponding call settles.
  const editOf = p => p?._note ?? textActions.get(p);
  const sendingEdits = new Set();
  let guardingEdits = false;
  let checkRefusedFields = false;
  function hasUnconfirmedEdits() {
    if (disposed) return false;
    for (const p of pendingEditPressed) {
      const draft = editOf(p);
      if (draft && connectedEditor(draft)) return true;
    }
    for (const draft of sendingEdits) {
      if (connectedEditor(draft)) return true;
    }
    if (!checkRefusedFields) return false;
    // A refused field is still copyable. Saving another field cannot
    // dismiss it, but replacing the record or retiring its owner can.
    for (const field of surface.querySelectorAll(recordEditor)) {
      const draft = textDrafts.get(field);
      if (draft?.sequence.refused && connectedEditor(draft)
          && field.dataset.record === (draft.visibleRecord ?? draft.record)
          && field.dataset.field === draft.field) return true;
    }
    checkRefusedFields = false;
    return false;
  }
  function warnBeforeLeaving(event) {
    if (!updateLeaveWarning()) return;
    event.preventDefault();
    event.returnValue = true;
  }
  function updateLeaveWarning() {
    const needed = hasUnconfirmedEdits();
    if (needed !== guardingEdits) {
      guardingEdits = needed;
      if (needed) doc.defaultView.addEventListener('beforeunload', warnBeforeLeaving);
      else doc.defaultView.removeEventListener('beforeunload', warnBeforeLeaving);
    }
    return needed;
  }

  // Keep an unconfirmed edit only in its original control. Never replay it
  // when a document is reopened or the workspace connection changes.
  let noteDraft = null;
  const unsavedNote = 'The note couldn’t be saved. Copy your changes before leaving.';
  async function warnUnsaved(owner) {
    const messages = await localeMessagesSoon(1500, globalThis, locale);
    if (!disposed && currentOwner(owner)) onToast(localized(messages, 'editor-unsaved', unsavedNote));
  }
  function refuseNote(draft) {
    if (draft.sequence.refused) return;
    draft.sequence.refused = true;
    checkRefusedFields = true;
    updateLeaveWarning();
    if (client.peer && surface.contains(draft.control)) void warnUnsaved(editorOwner());
  }
  const noteEditor = 'textarea.w-block-editor[data-record][data-field]';
  const deferredParagraphs = new WeakMap();

  const deferredProse = new WeakMap();
  const boundEditor = node => node?.matches?.('.w-block-prose') ? node.parentElement.firstElementChild : node;

  // Two workspaces can present the same record key and even the same markup.
  // A new owner needs a new control, including its browser-managed history.
  function editorOwner() {
    const peer = client.peer;
    return {peer, person:peer.userPublicKey, workspace:client.workspace, actions:peer.actions,
      peerWorkspace:peer.workspace, scope:peer.resourceScope?.workspace};
  }
  function currentOwner(owner) {
    const {peer, workspace} = client;
    return peer === owner.peer && peer.actions === owner.actions && peer.userPublicKey === owner.person
      && workspace === owner.workspace && peer.workspace === owner.peerWorkspace
      && peer.resourceScope?.workspace === owner.scope;
  }
  let noteOwner = null;
  function retirePreviousNoteEditor() {
    if (!noteOwner || currentOwner(noteOwner)) return false;
    for (const field of surface.querySelectorAll('[data-record][data-field]')) {
      if (field.matches(recordEditor)) (field.closest('.w-prose-field') ?? field).remove();
    }
    provisionalMap.clear();
    failedProvisionals.clear();
    noteOwner = null;
    noteDraft = null;
    paragraphSelection = null;
    if (guardingEdits) updateLeaveWarning();
    lastRenderedHtml = '';
    return true;
  }

  // Menu focus takes the browser selection away. Keep offsets in the
  // displayed line so they survive a switch between textarea and prose.
  let paragraphSelection = null;
  function rememberParagraph(target) {
    const control = boundEditor(target);
    if (resolvedAppId !== 'so.tilo.notes' || !client?.peer || !control?.matches?.(noteEditor)) return;
    paragraphSelection = null;
    const lines = control.value.split('\n');
    let place, start, end;
    if (target === control) {
      const head = control.value.slice(0, control.selectionStart);
      place = head.split('\n').length - 1;
      start = head.length - head.lastIndexOf('\n') - 1;
      end = start + control.selectionEnd - control.selectionStart;
      if (end > lines[place].length) return;
    } else {
      const selection = doc.getSelection();
      if (!selection?.rangeCount) return;
      const range = selection.getRangeAt(0);
      place = [...target.children].findIndex(block => block.contains(range.commonAncestorContainer));
      if (place < 0 || target.children[place].textContent !== lines[place]) return;
      const prefix = range.cloneRange();
      prefix.setStart(target.children[place], 0);
      end = prefix.toString().length;
      start = end - range.toString().length;
    }
    const {peer, workspace} = client;
    const {k:key, record, field} = control.dataset;
    paragraphSelection = {control, peer, workspace, person:peer.userPublicKey, start, end,
      origin:{key, record, field, place, before:lines[place]}};
  }

  function restoreParagraph({origin, start, end}, note) {
    const control = [...surface.querySelectorAll(noteEditor)].find(el => el.dataset.k === origin.key
      && el.dataset.record === origin.record && el.dataset.field === origin.field);
    if (!control || control.value.split('\n')[origin.place] !== origin.before) return;
    note.control = control;
    note.text = control.value;
    noteDraft = note;
    if (!control.hidden) {
      const offset = control.value.split('\n').slice(0, origin.place).join('\n').length + Number(origin.place > 0);
      control.focus({preventScroll:true});
      control.setSelectionRange(offset + start, offset + end);
      return;
    }
    const prose = control.parentElement.querySelector('.w-block-prose');
    const block = prose?.children[origin.place];
    if (!block || block.textContent !== origin.before) return;
    prose.focus({preventScroll:true});
    const point = offset => {
      const walker = doc.createTreeWalker(block, NodeFilter.SHOW_TEXT);
      for (let node; (node = walker.nextNode()); offset -= node.length) {
        if (offset <= node.length) return [node, offset];
      }
      return [block, block.childNodes.length];
    };
    doc.getSelection().setBaseAndExtent(...point(start), ...point(end));
  }

  // Reading innerText here would force layout on every keystroke and save
  // Chromium's caret placeholder (<br> or a second terminal newline).
  function proseText(prose) {
    const lines = [];
    for (const node of prose.childNodes) {
      const text = node.textContent.replace(/\n\n$/, '\n');
      if (node.nodeName === 'DIV') lines.push(text);
      else if (!lines.length) lines.push(text);
      else lines[lines.length - 1] += text;
    }
    return lines.join('\n');
  }

  // Keep the textarea as the single signed binding. Enable styled editing
  // only where pasted HTML is stripped by the browser and each block maps
  // exactly to one line. A draft owns its DOM selection and native undo stack.
  function prepareProse(root) {
    if (resolvedAppId !== 'so.tilo.notes' || !client?.peer) return;
    for (const field of root.querySelectorAll(noteEditor)) {
      let wrap = field.parentElement;
      if (!wrap?.matches('.w-prose-field')) {
        wrap = doc.createElement('div');
        wrap.className = 'w-prose-field';
        field.before(wrap);
        wrap.append(field);
      }
      wrap.dataset.k = field.dataset.k + '~prose';
      const prose = wrap.querySelector(':scope > .w-block-prose');
      if (prose) {
        try { prose.contentEditable = 'plaintext-only'; } catch { continue; }
        prose.hidden = false;
        field.hidden = true;
      }
      const current = noteDraft?.control ?? boundEditor(doc.activeElement);
      if (!current?.matches?.(noteEditor) || !surface.contains(current)
          || current.dataset.record !== field.dataset.record || current.dataset.field !== field.dataset.field
          || current.dataset.k !== field.dataset.k) continue;
      if (!prose && !current.hidden) continue;
      wrap.heldEditor = current.parentElement;
      if (noteDraft) continue;
      deferredProse.set(current, wrap);
      // A peer can edit a different paragraph without invalidating this
      // selection. Structural changes and selected blocks wait until blur.
      const live = current.parentElement.querySelector(':scope > .w-block-prose');
      const selection = doc.getSelection();
      if (!live || !prose || !selection?.rangeCount || live.childElementCount !== prose.childElementCount
          || live.childNodes.length !== live.childElementCount) continue;
      const lines = current.value.split('\n');
      if (lines.length !== live.childElementCount) continue;
      const range = selection.getRangeAt(0);
      for (const [i, block] of [...live.children].entries()) {
        const incoming = prose.children[i];
        if (range.intersectsNode(block) || block.isEqualNode(incoming)) continue;
        block.replaceWith(incoming.cloneNode(true));
        lines[i] = incoming.textContent;
      }
      current.value = lines.join('\n');
    }
  }

  // Morphing normally leaves a focused textarea alone. Let other paragraphs
  // catch up without moving the selection within the person's own paragraph.
  // A change to the selection itself waits until the person leaves the field.
  function refreshParagraphs(control, next) {
    deferredParagraphs.delete(control);
    if (control.value === next) return;
    const {value, selectionStart: start, selectionEnd: end, selectionDirection} = control;
    const lines = value.split('\n');
    const incoming = next.split('\n');
    const row = value.slice(0, start).split('\n').length - 1;
    if (lines.length !== incoming.length || lines[row] !== incoming[row]
        || value.slice(start, end).includes('\n')) {
      deferredParagraphs.set(control, next);
      return;
    }
    const shift = incoming.slice(0, row).join('\n').length - lines.slice(0, row).join('\n').length;
    control.value = next;
    control.setSelectionRange(start + shift, end + shift, selectionDirection);
  }

  async function invokeParagraph(p, resource) {
    const draft = p._note;
    if (draft.sequence.refused) throw new Error(unsavedNote);
    const connected = () => connectedEditor(draft);
    return sendParagraph(client, resolvedAppId, p, resource, connected);
  }

  function finishQuestion(draft, sent) {
    const {field, record, key, text} = draft;
    if (pendingQuestions.get(field) !== draft) return;
    pendingQuestions.delete(field);
    field.removeAttribute('aria-busy');
    // A suspended composer owns its state until web_answer_call. Only
    // older windows need the manual clear or restoration below.
    if (draft.deferred) return;
    if (!sameSession(draft) || !surface.contains(field)
        || field.dataset.k !== key || field.dataset.record !== record
        || field.value !== (sent ? text : '')) return;
    // Edit the original state slot too, so the next render can't bring it
    // back. A subsequent input, even an identical draft, owns its own slot.
    field.value = sent ? '' : text;
    sendWebCmd({kind: 'edit', key, level: field.dataset.lvl || 'root', text: field.value, mode: 'edit'});
  }

  // Check the conversation's offer before Chat makes an optimistic message
  // and consumes the private draft. Typing never sends a draft to the host.
  const checkingSend = new WeakSet();
  let picking = null;
  async function chooseFiles(request, control, supplied = null) {
    const caller = handle;
    const owner = client?.peer && editorOwner();
    const pending = {control, cancelled:false};
    const current = () => !pending.cancelled && !disposed && caller === handle &&
      owner && currentOwner(owner) && sameSession(owner);
    const answer = files => JSON.parse(engine.mod.web_act(caller, JSON.stringify({
      kind:'chosen-files', id:request.id, files,
    })));
    let answered = false;
    const label = control.getAttribute('aria-label');
    const title = control.getAttribute('title');
    picking = pending;
    try {
      if (!current() || !client.uploadFile) throw Error('Connect to your workspace to attach files.');
      const files = supplied ?? await new Promise(resolve => {
        const input = doc.createElement('input');
        input.type = 'file';
        input.multiple = request.multiple;
        input.accept = request.accept.join(',');
        input.oncancel = () => resolve([]);
        input.onchange = () => resolve([...input.files]);
        input.click();
      });
      if (!request.multiple && files.length > 1) throw Error('Attach one file at a time.');
      if (supplied && request.accept.length && files.some(file => !request.accept.some(type => {
        const pattern = type.toLowerCase();
        return pattern.startsWith('.') ? file.name.toLowerCase().endsWith(pattern)
          : pattern.endsWith('/*') ? file.type.startsWith(pattern.slice(0, -1))
          : file.type === pattern;
      }))) throw Error('This file type cannot be attached here.');
      if (!files.length || !current()) return;
      control.dataset.uploading = 'moving';
      control.setAttribute('aria-busy', 'true');
      const uploaded = [];
      const total = files.reduce((sum, file) => sum + file.size, 0);
      let sent = 0;
      let percent = -1;
      const progress = bytes => {
        if (!current() || !control.dataset.uploading) return;
        const value = Math.floor(100 * (sent + bytes) / Math.max(1, total));
        if (percent === value) return;
        percent = value;
        control.title = `Cancel upload (${value}%)`;
        control.setAttribute('aria-label', control.title);
        control.style.setProperty('--uploaded', value + '%');
      };
      progress(0);
      for (const file of files) {
        const hash = await client.uploadFile(file, {current, progress});
        if (!current()) return;
        sent += file.size;
        uploaded.push({name:file.name, media:file.type, size:file.size, hash});
      }
      pending.committing = true;
      if (control.dataset.uploading) {
        control.dataset.uploading = 'saving';
        control.style.removeProperty('--uploaded');
        control.title = 'Attaching files…';
        control.setAttribute('aria-label', control.title);
      }
      const result = answer(uploaded);
      answered = true;
      if (!result.ok) throw Error(result.message);
      for (const press of result.pressed) press._uploadOwner = owner;
      await forwardPressed(result.pressed);
    } catch (error) {
      if (!pending.cancelled && !disposed && caller === handle && (!owner || currentOwner(owner))) {
        onToast(error.message || 'Could not attach files.');
      }
    } finally {
      picking = null;
      if (control.hasAttribute('data-uploading')) {
        delete control.dataset.uploading;
        control.style.removeProperty('--uploaded');
        if (title == null) control.removeAttribute('title'); else control.title = title;
        if (label == null) control.removeAttribute('aria-label'); else control.setAttribute('aria-label', label);
        control.removeAttribute('aria-busy');
      }
      if (!answered && !disposed && caller === handle) answer([]);
    }
  }

  async function activate(control, cmd, {submitted = null} = {}) {
    if (picking?.control === control && control.dataset.uploading) {
      if (!picking.committing) picking.cancelled = true;
      return;
    }
    if (picking?.control.dataset.uploading && picking.control.closest('.w-docked-foot')?.contains(control) &&
        (cmd.event === 'submit' || control.matches('[data-icon="send"]'))) {
      onToast('Wait for the upload to finish before sending.');
      return;
    }
    if (startingAssistant && firstComposer()?.field === control) return;
    // Enter submits the paired draft. A hidden, stale or ambiguous target
    // must not turn its primary into an empty creation.
    if (cmd.event === 'press' && cmd.value === undefined && control.matches('button[data-entry-key]')) {
      if (!surface.contains(control) || control.matches(':disabled,[aria-disabled=true]') ||
          surface.querySelector('.w-modal-backdrop')) return;
      const key = control.dataset.entryKey;
      const targets = [...surface.querySelectorAll('[data-entry-key]:not(button)')]
        .filter(node => node.dataset.entryKey === key);
      if (targets.length !== 1) return;
      const [node] = targets;
      const fields = node.matches('input') ? [node] : node.querySelectorAll('input');
      const [field] = fields;
      if (fields.length === 1 && field.matches('input[type=text][data-submit="1"][data-a="edit"]:enabled:not([readonly])') &&
          field.dataset.k && key.slice(key.indexOf(':') + 1) === field.dataset.k &&
          field.dataset.record === control.dataset.record &&
          !field.closest('[hidden],[inert],[aria-disabled=true],[aria-hidden=true]') && field.getClientRects().length) {
        field.focus();
      }
      return;
    }
    if (cmd.event === 'submit' && control.matches('input.entry[type=text][data-record]')) {
      const entry = {control, record: control.dataset.record, text: control.value};
      sendWebCmd(cmd, {entry, submitted});
      return;
    }
    const assistant = resolvedAppId === 'so.tilo.assistant' && !!client?.peer;
    const chat = resolvedAppId === 'so.tilo.chat' && !!client?.resolveTarget;
    const row = (assistant || chat) && control.parentElement;
    const field = row && row.querySelector(assistant
      ? ':scope > textarea.w-rich-input[data-submit][data-record][data-a="edit"]'
      : ':scope > textarea.w-rich-input[data-submit][data-field]');
    const button = field && row.querySelector(assistant
      ? ':scope > button:is(.primary,[data-icon="send"])[data-record]'
      : ':scope > button.primary[data-record]');
    if (!button || (control !== field && control !== button)) {
      // Only a gesture in this conversation can hand focus to its draft.
      // A quote arriving with a remote update must not interrupt reading.
      const reply = control.matches('.w-msg [data-icon="reply"]');
      const dismiss = control.matches('.w-docked-foot .w-quote [data-ev="dismiss"]');
      const dock = (reply || dismiss) && control.closest('.w-docked');
      // A starter edits the first question. Keep the gesture local to its
      // own composer and leave navigation and incoming draft changes alone.
      const starter = control.matches('.w-empty.inline + .w-col > button.plain[data-fill]')
        && control.closest('.w-docked[data-centre]');
      const draft = starter && starter.querySelector(':scope > .w-docked-foot textarea.w-rich-input[data-submit]:read-write');
      const inserting = draft && !draft.value;
      if (cmd.event === 'choose' && control.closest('.w-toolbar .w-menu-popup') && paragraphSelection) {
        const {control:editor, origin} = paragraphSelection;
        if (sameSession(paragraphSelection) && surface.contains(editor) && editor.dataset.k === origin.key
            && editor.dataset.record === origin.record && editor.dataset.field === origin.field
            && editor.value.split('\n')[origin.place] === origin.before) {
          if (noteDraft?.sequence.refused) return refuseNote(noteDraft);
          cmd.paragraph = origin;
        }
      }
      const result = sendWebCmd(cmd, {submitted, gesture:control});
      if (result?.ok && inserting && draft.isConnected && draft.value) {
        draft.focus({preventScroll:true});
        draft.setSelectionRange(draft.value.length, draft.value.length);
      }
      if (result?.ok && dock?.isConnected) {
        const foot = dock.querySelector(':scope > .w-docked-foot');
        if (foot && !!foot.querySelector('.w-quote') === reply) {
          foot.querySelector('textarea.w-rich-input[data-submit]')?.focus({preventScroll:true});
        }
      }
      return;
    }
    if (checkingSend.has(field) || pendingQuestions.has(field)) return;
    if (client.peer && 'resourceScope' in client.peer && !client.peer.resourceScope) {
      onToast('Chat is disconnected. Your draft is still here.');
      return;
    }
    const text = field.value;
    const embedded = assistant && button.dataset.sendTo?.startsWith('tl:so.tilo.chat:');
    if (assistant && !embedded) {
      const {peer, workspace} = client;
      const question = {field, record: field.dataset.record, key: field.dataset.k,
        text, peer, person: peer.userPublicKey, workspace};
      sendWebCmd(cmd, {question});
      return;
    }
    checkingSend.add(field);
    const provider = 'so.tilo.chat';
    const draftRecord = field.dataset.record;
    const resource = button.dataset.sendTo || toPublishedResourceAddress(provider, button.dataset.record);
    const session = client.peer && {peer:client.peer, person:client.peer.userPublicKey, workspace:client.workspace};
    try {
      // A channel created just before this press must first obtain its
      // published address. Never ask to send to the provisional address.
      await forwardChain;
      if (disposed || failedProvisionals.has(resource)) return;
      const published = provisionalMap.get(resource) ?? resource;
      const target = await client.resolveTarget(provider, 'send', {resource: published});
      const current = published === resource ? field : findRecordControl(published, field);
      const submit = current?.parentElement?.querySelector(':scope > button.primary[data-record]');
      if (disposed || (session && !sameSession(session)) || !current || !surface.contains(current)
          || !submit || current.value !== text || (published === resource && current.dataset.record !== draftRecord)
          || (submit.dataset.sendTo || toPublishedResourceAddress(provider, submit.dataset.record)) !== published) return;
      if (!target || target.provider !== provider || target.address?.resource !== published || target.address.action !== 'send') {
        onToast('You can’t send messages in this conversation. Your draft is still here.');
        return;
      }
      const source = control === field ? current : submit;
      const composer = {control: current, record: current.dataset.record, text, target, session};
      sendWebCmd({...cmd, key: source.dataset.k}, {composer});
    } catch (error) {
      if (!disposed) onToast(formatFriendlyError('send', error?.message ?? error));
    } finally {
      checkingSend.delete(field);
    }
  }

  // If a refusal races the offer, recover only into the same empty editor.
  function restoreSubmission(draft) {
    if (!draft?.text || disposed) return;
    const field = findRecordControl(draft.record, draft.control);
    if (!field || field.value) return;
    field.value = draft.text;
    sendWebCmd({
      kind: 'edit', key: field.dataset.k, level: field.dataset.lvl || 'root',
      text: draft.text, mode: field.dataset.bind || field.dataset.a || 'edit',
    });
  }

  const host = doc.createElement('div');
  host.className = 'ts-tl-host';
  host.style.cssText = 'flex:1;min-width:0;min-height:0;height:100%;position:relative;overflow:auto;display:flex;flex-direction:column;';
  host.dataset.tlDir = appDir;
  host.dataset.tlApp = appId || appDir;
  host.dataset.tlLabel = appLabel || appDir;
  renderSkeleton();
  container.appendChild(host);

  const styleEl = doc.createElement('style');
  const surface = doc.createElement('div');
  surface.addEventListener('load', ({target}) => {
    if (target.matches?.('img.w-portrait:not([data-portrait])') && target.naturalWidth) target.dataset.ready = '';
  }, true);
  const switches = settingSwitches(surface, edit =>
    edit.epoch === navEpoch && edit.handle === handle && sameSession(edit) &&
      (!edit.range || (currentOwner(edit) && !edit.actions?.retired?.aborted)), async edit => {
      const messages = await localeMessagesSoon(1500, globalThis, locale || undefined).catch(() => null);
      if (switches.owns(edit) && edit.state === 'unknown') {
        onToast(localized(messages, 'setting-unconfirmed', 'Couldn’t confirm the saved setting.'));
      }
    });
  const noteSwapInput = () => lastSwapInput.set(surface, doc.defaultView.performance.now());
  surface.addEventListener('pointerdown', noteSwapInput, true);
  surface.addEventListener('keydown', noteSwapInput, true);
  surface.addEventListener('click', noteSwapInput, true);
  let pictures, localImages;
  const sources = new Map();
  function pictureSource(key) {
    const entry = sources.get(key);
    return entry && entry.workspace === client?.workspace && entry.source === windowSource(key)
      ? entry.source : null;
  }
  let emojiPicker;
  let dock, runs, panelDrag, boards, swipes, flights, canvases, drawings, inView, edges, disposeDrops, dragPane, audio, tools, paths, tables;
  surface.style.cssText = 'flex:1;min-height:0;width:100%;height:100%;position:relative;display:flex;flex-direction:column;';

  // The desktop scrolls its canvas, documents and docks independently.
  // A shrinking window must never create or remove an outer scrollbar:
  // that shifts the destination after the flight has measured it.
  if (resolvedAppId === 'so.tilo.shell') surface.style.overflow = 'clip';

  function renderSkeleton() {
    host.textContent = '';
  }

  function renderError(title, detail) {
    if (documentView) {
      documentView.failed();
      return;
    }
    host.innerHTML = '';
    const wrap = doc.createElement('div');
    wrap.className = 'w-empty';
    wrap.style.cssText = 'margin:auto;max-width:420px;padding:32px 24px;text-align:center;display:flex;flex-direction:column;align-items:center;gap:10px;';
    const h = doc.createElement('h2');
    h.className = 'w-empty-title';
    h.style.cssText = 'margin:0;font-size:18px;font-weight:650;';
    h.textContent = title || 'Couldn’t open this page';
    const friendly = formatFriendlyError('', detail);
    const p = doc.createElement('p');
    p.className = 'w-empty-msg w-empty-err';
    p.style.cssText = 'margin:0;font-size:13.5px;opacity:0.8;line-height:1.5;';
    p.textContent = friendly;
    const btn = doc.createElement('button');
    btn.type = 'button';
    btn.className = 'w-btn primary';
    btn.textContent = 'Try again';
    btn.addEventListener('click', () => { void open(); });
    wrap.append(h, p, btn);
    const rawDetail = String(detail ?? '').trim();
    if (rawDetail && rawDetail !== friendly) {
      const details = doc.createElement('details');
      details.style.cssText = 'width:100%;margin-top:8px;text-align:left;font-size:12px;opacity:0.75;';
      const summary = doc.createElement('summary');
      summary.textContent = 'Technical details';
      summary.style.cssText = 'cursor:pointer;user-select:none;';
      const pre = doc.createElement('pre');
      pre.style.cssText = 'margin:8px 0 0;padding:10px;border-radius:8px;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;';
      pre.textContent = rawDetail;
      details.append(summary, pre);
      wrap.append(details);
    }
    host.appendChild(wrap);
  }

  const nativeSizing = doc.defaultView?.CSS?.supports('field-sizing', 'content');
  const composerField = '.w-row > textarea.w-rich-input[data-submit]:has(+ .w-btn.icon-only), ' +
    '.w-card-body > textarea.w-rich-input[data-submit]';
  // Treat the breathing room inside a composer as part of its field.
  // Only bare layout boxes qualify. Buttons, text and popovers keep their
  // native gestures, even when the picker itself contains another editor.
  function draftAtGap(event) {
    if (event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey ||
        event.altKey || event.shiftKey) return;
    let box = event.target;
    if (box.matches?.('.w-spacer')) box = box.parentElement;
    if (!box.matches?.('.w-col, .w-card, .w-card-body, .w-row') ||
        box.matches('[data-ev], [data-a], .interactive')) return;
    const draft = 'textarea.w-rich-input[data-submit]:read-write';
    if (box.matches('.w-card')) return box.querySelector(':scope > .w-card-body > ' + draft);
    if (box.matches('.w-row')) {
      const direct = box.querySelector(':scope > ' + draft + ':has(+ .w-btn.icon-only)');
      if (direct) return direct;
      // Only the tool row immediately following a draft shares its focus.
      if (!box.matches('.w-row:has(> ' + draft + ') + .w-row, ' + draft + ' + .w-row')) return;
      box = box.parentElement;
    }
    if (box.matches('.w-docked-foot .w-col')) {
      return box.querySelector(':scope > .w-row:has(+ .w-row) > ' + draft);
    }
    if (box.matches('.w-card-body')) return box.querySelector(':scope > ' + draft);
  }
  surface.addEventListener('mousedown', event => {
    // Don't blur, commit and refocus an active field on a padding click.
    if (doc.activeElement?.matches(composerField) && doc.activeElement === draftAtGap(event)) {
      event.preventDefault();
    }
  });
  surface.addEventListener('click', event => {
    const field = draftAtGap(event);
    if (!field || field === doc.activeElement || doc.getSelection()?.isCollapsed === false) return;
    field.focus({preventScroll:true});
  });
  // The same DOM can outlive the page, its foreground tab or its owner.
  function viewportOwner() {
    const opening = openingRecipient, visible = visibilityEpoch, page = handle;
    const current = client?.peer && pressRecipient(client, opening);
    return () => !disposed && page === handle && opening === openingRecipient && visible === visibilityEpoch &&
      pressVisible(host, surface, windowBar) && (current ? current() : !client?.peer);
  }

  let releaseFocus;
  surface.addEventListener('focusin', ({target}) => {
    // A sidebar can stay mounted as a drawer becomes a column. Follow
    // the focused destination in its own scroll pane across that change.
    if (target.matches?.('.w-nav-item[data-nav-key]')) {
      const pane = target.closest('.w-scroll');
      const sidebar = target.closest('.w-nav-sidebar');
      if (!sidebar?.contains(pane) || pane.matches('.across')) return;
      const current = viewportOwner(), epoch = navEpoch, key = target.dataset.navKey;
      releaseFocus?.();
      releaseFocus = followPaneFocus(target, pane, () =>
        current() && epoch === navEpoch && surface.contains(sidebar) && sidebar.contains(pane) &&
        target.closest('.w-scroll') === pane && target.dataset.navKey === key &&
        !target.matches(':disabled,[aria-disabled=true]'));
      return;
    }
    if (drawer && target.matches?.('.w-tree-node[aria-selected=true][data-resource]')) {
      const opened = drawer, resource = target.dataset.resource;
      const pane = target.closest('.w-docked-content');
      if (!pane || !opened.shell.querySelector(drawerQuery)?.contains(pane)) return;
      releaseFocus?.();
      releaseFocus = followPaneFocus(target, pane, () => opened === drawer && opened.current() &&
        pane.contains(target) && target.ariaSelected === 'true' && target.dataset.resource === resource);
      return;
    }
    // The picker can wrap while its content pane shrinks. Follow only the
    // original focused choice, independently of which colour is selected.
    if (target.matches?.('.w-color-picker[role=group] > button.w-swatch[data-k][data-val]')) {
      const picker = target.parentElement;
      const owner = '.w-nav-content, .w-scroll, .w-nav-pane-body, .w-docked-content';
      const pane = picker.closest(owner);
      if (!pane?.matches('.w-nav-main > .w-nav-content')) return;
      const current = viewportOwner(), epoch = navEpoch;
      const {k, val} = target.dataset;
      const {record, field, k:group} = picker.dataset;
      releaseFocus?.();
      releaseFocus = followPaneFocus(target, pane, () =>
        current() && epoch === navEpoch && surface.contains(pane) && picker.closest(owner) === pane &&
        target.parentElement === picker && picker.dataset.k === group && picker.dataset.record === record &&
        picker.dataset.field === field && target.dataset.k === k && target.dataset.val === val &&
        !target.matches(':disabled') && !target.closest('[aria-disabled=true]'));
      return;
    }
    const field = boundEditor(target);
    if (!field?.matches?.(noteEditor) || (field !== target && !target.isContentEditable)) return;
    const pane = target.closest('.w-scroll');
    if (!pane) return;
    const current = viewportOwner(), epoch = navEpoch;
    const {k, lvl, field:name, record} = field.dataset;
    releaseFocus?.();
    releaseFocus = followPaneFocus(target, pane, () =>
      current() && epoch === navEpoch && surface.contains(pane) && target.closest('.w-scroll') === pane &&
      field === boundEditor(target) && field.dataset.k === k && field.dataset.lvl === lvl &&
      field.dataset.record === record && field.dataset.field === name &&
      !field.matches(':disabled,[readonly]') && !target.closest('[aria-readonly=true],[aria-disabled=true]'));
  });

  const revisionField = '.w-msg textarea.w-rich-input[data-field-cancel]';
  // Wrapping or opening the keyboard can push the actions below the fold.
  // Follow the focused draft inside its own pane. A docked composer
  // already has a reserved row outside the scrolling conversation.
  let releaseComposer;
  surface.addEventListener('focusin', event => {
    const field = event.target;
    const revision = field.matches?.(revisionField);
    if (!revision && !field.matches?.(composerField)) return;
    const docked = field.closest('.w-docked-foot');
    const pane = docked ? null : field.closest(revision ? '.w-docked-content, .w-scroll, .w-nav-content' : '.w-scroll');
    const row = field.parentElement;
    // Keep the buttons clear of the fade at the transcript edge.
    const inset = revision ? 22 : 8;
    let previousHeight;
    releaseComposer?.();
    releaseComposer = followDraftEnd(field, {
      fitWidth: nativeSizing ? null : autogrowTextarea,
      pane,
      reveal: pane ? revealRow : null,
    });
    function revealRow() {
      const view = pane.getBoundingClientRect();
      const scale = view.height / pane.offsetHeight;
      if (!scale || !pane.clientHeight) return;
      const first = previousHeight === undefined;
      const oldBottom = view.top + (previousHeight ?? pane.clientHeight) * scale;
      previousHeight = pane.clientHeight;
      // A phone keyboard can hide the entire edit. Size the writing area
      // around Save and Cancel, even inside a zoomed conversation card.
      if (revision) {
        const controls = row.offsetHeight - field.offsetHeight;
        const limit = Math.max(44, Math.min(180, pane.clientHeight - controls - 2 * inset)) + 'px';
        if (field.style.getPropertyValue('--revision-room') !== limit) field.style.setProperty('--revision-room', limit);
      }
      const box = row.getBoundingClientRect();
      // Leave a reader who scrolled away alone. On shrink check the old
      // edge, before the keyboard took space away from the transcript.
      if (box.height > view.height || (!(revision && first) &&
          (box.bottom <= view.top || box.top >= (revision ? oldBottom : view.bottom)))) return;
      const margin = Math.min(inset * scale, (view.height - box.height) / 2);
      const delta = Math.min(0, box.top - view.top - margin) + Math.max(0, box.bottom - view.bottom + margin);
      if (Math.abs(delta) < scale) return;
      const smooth = revision && first && Math.abs(delta) < view.height &&
        doc.defaultView.matchMedia('(prefers-reduced-motion: no-preference)').matches;
      pane.scrollBy({top:delta / scale, behavior:smooth ? 'smooth' : 'instant'});
    }
  });

  function autogrowTextarea(ta) {
    if (!ta || ta.hidden || ta.tagName !== 'TEXTAREA') return;
    // Let the browser wrap and shrink the composer, including on a pane resize.
    const documentBody = ta.matches('.w-block-editor[data-autogrow], textarea[data-single-line]');
    if (nativeSizing && (documentBody || ta.matches('.w-docked-foot textarea.w-input, ' + composerField + ', ' + revisionField)) &&
        !ta.hasAttribute('data-autogrow-max') && !ta.hasAttribute('data-autogrow-min')) return;
    ta.style.height = 'auto';
    // Both opening and docked drafts have a pane-relative CSS maximum.
    // Keep their full intrinsic height so the draft can expand again on resize.
    const draft = ta.matches('.w-docked-foot textarea.w-rich-input.w-input, .w-card-body > textarea.w-rich-input[data-submit]');
    const max = Number(ta.dataset?.autogrowMax) || (documentBody || draft ? Infinity : 180);
    const min = Number(ta.dataset?.autogrowMin) || 36;
    // A draft uses transparent borders to clip at complete lines.
    // scrollHeight omits those insets from the border-box height.
    const edges = draft ? ta.offsetHeight - ta.clientHeight : 0;
    const next = Math.min(max, Math.max(min, ta.scrollHeight + edges));
    ta.style.height = `${next}px`;
  }

  function attachCallTiles() {
    if (typeof voiceController?.attachTile !== 'function') return;
    for (const el of surface.querySelectorAll('.tilo-call[data-live]')) {
      if (attachedCallTiles.has(el)) continue;
      attachedCallTiles.add(el);
      try {
        voiceController.attachTile(el);
      } catch (err) {
        console.error('voice tile attach error:', err);
      }
    }
  }

  function enableEditableBlocks() {
    for (const el of surface.querySelectorAll('[data-a="edit"]')) {
      if (!el.getAttribute('contenteditable') && el.tagName !== 'INPUT' && el.tagName !== 'TEXTAREA' && el.tagName !== 'SELECT') {
        try {
          el.setAttribute('contenteditable', 'plaintext-only');
          if (el.contentEditable !== 'plaintext-only') {
            el.setAttribute('contenteditable', 'true');
          }
        } catch {
          el.setAttribute('contenteditable', 'true');
        }
      }
    }
    for (const ta of surface.querySelectorAll('textarea[data-autogrow], .w-docked-foot textarea.w-input')) {
      autogrowTextarea(ta);
    }
    attachCallTiles();
  }

  function scheduleHydrate(delayMs = 120) {
    if (disposed) return;
    if (documentView) {
      documentReady = false;
      documentView.changed(null);
    }
    clearTimeout(hydrateDebounceTimer);
    hydrateDebounceTimer = setTimeout(() => {
      if (!disposed) void hydrateFromWorkspace();
    }, delayMs);
  }

  async function triggerDownload(contentRef, fileName) {
    if (!client?.downloadLink || !contentRef) return;
    try {
      const url = await client.downloadLink(contentRef, fileName || 'download');
      const a = doc.createElement('a');
      a.href = url;
      a.download = fileName || '';
      a.rel = 'noopener';
      a.style.display = 'none';
      doc.body.appendChild(a);
      a.click();
      a.remove();
    } catch (err) {
      console.warn('tilolang-web download failed:', err);
      onToast(formatFriendlyError('download', err?.message ?? err));
    }
  }

  function openModelSettings(section = 'models') {
    if (typeof onSessionAction !== 'function') return false;
    try {
      return Boolean(onSessionAction({
        action: 'open_app',
        argument: {app: 'so.tilo.settings', section},
      }));
    } catch (err) {
      console.error('session action handler error:', err);
      return false;
    }
  }

  /** Forward every typed action pressed inside the `.tl` view to the live workspace. */
  let forwardChain = Promise.resolve();
  let modelSignIn = null;
  // The provider tab belongs to the whole sign-in, including gaps between polls.
  let modelPopup = null;
  function closeModelPopup(id) {
    if (!modelPopup || modelPopup.id !== id) return;
    const {tab} = modelPopup;
    modelPopup = null;
    try { if (!tab.closed) tab.close(); } catch { /* detached by the provider */ }
  }
  let startingAssistant = null;
  let firstSendMessages;
  // With a model connected, the first Enter or Send can both create the
  // assistant and submit through the ordinary conversation composer. An
  // empty Start chat, a provider connection or a restored draft never sends.
  function firstComposer() {
    const field = questionField();
    const card = field?.closest('.w-card-body');
    const button = card?.querySelector(':scope > .w-row > button.primary[data-ev="press"]');
    if (!button || !client?.peer?.membership?.finishAssistant) return null;
    return {field, button};
  }
  async function labelFirstSend() {
    const opening = firstComposer();
    if (!opening) return;
    const {field, button} = opening;
    const label = button.querySelector('span');
    if (!label) return;
    const language = locale;
    firstSendMessages ??= localeMessagesSoon(1500, globalThis, language || undefined);
    const messages = await firstSendMessages;
    if (language !== locale || !surface.contains(field) || !surface.contains(button)) return;
    const writing = Boolean(field.value.trim());
    button.toggleAttribute('data-submit-question', writing);
    button.disabled = !!startingAssistant;
    label.textContent = startingAssistant
      ? localized(messages, 'assistant-starting-chat', 'Starting chat…')
      : writing ? localized(messages, 'assistant-send', 'Send')
        : localized(messages, 'assistant-start-chat', 'Start chat');
  }

  async function sendOpeningQuestion(start, agent, answer) {
    if (!start.text || !sameSession(start)) return;
    const changed = async () => {
      const messages = await firstSendMessages;
      if (sameSession(start)) onToast(localized(messages, 'assistant-review-draft',
        'The conversation changed. Review your draft before sending.'));
    };
    await hydrateFromWorkspace({force:true});
    const field = questionField();
    if (!start.text || !sameSession(start) || start.peer.actions !== start.actions ||
        start.actions?.retired?.aborted || navEpoch !== start.epoch) return;
    if (!field?.closest('.w-docked-foot') || field.value !== start.text ||
        field.dataset.record !== start.record) return changed();
    // Resolve the typed submission in the newly mounted window. A concurrent
    // change of main assistant must never redirect this private question.
    const key = field.dataset.k;
    const result = JSON.parse(engine.mod.web_act(handle, JSON.stringify({
      kind:'fire', event:'submit', key, level:field.dataset.lvl || 'root', value:start.text,
    })));
    const [call] = result.pressed ?? [];
    const recipient = call?.argument?.who?.agent;
    if (!result.ok || result.pressed?.length !== 1 || !call?.call_id ||
        parseTargetApp(call, resolvedAppId) !== 'so.tilo.chat' || call.action !== 'write_to' ||
        recipient?.id !== agent || recipient.person !== start.person ||
        call.argument.body !== start.text || call.argument.reply_to || call.argument.attachments?.length) {
      for (const pending of result.pressed ?? []) await answer(pending.call_id, {ok:false, error:'Conversation changed'});
      return changed();
    }
    call._question = {...start, field, key, deferred:true};
    pendingQuestions.set(field, call._question);
    field.setAttribute('aria-busy', 'true');
    await runForwardPressed([call]);
  }

  // A remote host can create the record but cannot sign membership or
  // triggers as its caller. Check the actual result against both readings.
  async function finishAssistant(session, agent) {
    const {peer, person} = session;
    const current = () => sameSession(session) && peer.actions === session.actions && !peer.actions?.retired?.aborted;
    if (!current() || !person || typeof agent !== 'string' || !agent) throw new Error('Assistant setup was interrupted.');
    const [roster, members] = await Promise.all([
      client.read('tilo.workspace', 'derived:tilo.workspace.agent@tab:0000000000000000', {throwOnError:true, noDedupe:true}),
      client.read('tilo.workspace', 'workspace/members', {throwOnError:true, noDedupe:true}),
    ]);
    const row = Object.values(extractReadingRecord(roster)?.agents ?? {}).find(item => item.id === agent);
    const people = extractReadingRecord(members)?.people;
    if (!current() || row?.acts_for !== person || row.name !== 'Assistant' || row.sub || row.mcp_client ||
        (row.state && (row.state.$variant ?? row.state) !== 'active') ||
        !Array.isArray(people) || !people.some(item => item.actor?.member?.person === person && !item.removed)) {
      throw new Error('The workspace couldn’t confirm your assistant.');
    }
    const member = people.find(item => item.actor?.member?.agent?.id === agent);
    if (member && !member.removed && member.actor.member.agent.person === person) return;
    if (member) throw new Error('The assistant no longer has access to this workspace.');
    await peer.membership.finishAssistant(agent);
  }

  function forwardPressed(pressedList) {
    if (!Array.isArray(pressedList) || pressedList.length === 0 || !client) {
      return forwardChain;
    }
    // A later date is already visible before its workspace call leaves
    // the queue. Retire only the earlier unavailable-navigation notice.
    if (resolvedAppId === 'so.tilo.calendar' && pressedList.some(p => p && calendarNavigation(resolvedAppId, p))) {
      calendarSelection++;
    }
    if (isBrowser()) {
      for (const press of pressedList) prepareLibrary(press);
    }
    const feedback = feedbackOwner(pressedList);
    const drafts = pressedList.map(editOf).filter(Boolean);
    if (!drafts.length) return enqueueForward(() => runForwardPressed(pressedList, feedback));
    for (const draft of drafts) sendingEdits.add(draft);
    updateLeaveWarning();
    return enqueueForward(async () => {
      try {
        await runForwardPressed(pressedList, feedback);
      } finally {
        for (const draft of drafts) sendingEdits.delete(draft);
        if (guardingEdits) updateLeaveWarning();
      }
    });
  }

  function enqueueForward(run) {
    const next = forwardChain.then(run);
    forwardChain = next.catch(() => {});
    return next;
  }

  let latestCalculation;
  let calendarSelection = 0;
  let visibilityEpoch = 0;
  let openingRecipient = () => false;
  let reportedPresses = pressReports();
  function currentPress() {
    const opening = openingRecipient, page = handle, epoch = navEpoch, visible = visibilityEpoch;
    const recipient = pressRecipient(client, opening);
    return () => !disposed && opening === openingRecipient && recipient() &&
      page != null && page === handle && epoch === navEpoch && visible === visibilityEpoch &&
      pressVisible(host, surface, windowBar);
  }

  function feedbackOwner(pressedList) {
    const current = currentPress();
    // Translation can outlive the queue slot. Remember only the invocation,
    // never the expression, and only for a press admitted by this opening.
    if (resolvedAppId === 'so.tilo.calculator' && pressedList && current()) {
      for (const p of pressedList) {
        if (p && calculatorPress(resolvedAppId, p, p.resource)) latestCalculation = p.invocation;
      }
    }
    const selection = calendarSelection;
    return pressReporter(current, reportedPresses, resolvedAppId,
      () => selection === calendarSelection, p => latestCalculation && latestCalculation !== p.invocation);
  }

  // Direct Library presses share the normal forwarding chain. Only adjacent
  // unissued filter edits may replace one another, never across another command.
  const library = new WeakMap();
  let lastFilter, lastSection, issuedLibrary, libraryTail;
  let libraryFailure = 0;
  function prepareLibrary(press) {
    const action = press?.action && normalizeActionName(press.action);
    const filter = action === 'set-library-filter' || action === 'clear-library-filter';
    const previous = lastFilter;
    lastFilter = null;
    if (!action || press.call_id || !(filter ||
        (action === 'open-library' && ['history','bookmarks','downloads','extensions'].includes(press.argument?.section)))) return;
    const current = currentPress();
    const report = pressReporter(current, reportedPresses);
    const warn = error => report(press, error, () => localeMessagesSoon(1500, globalThis, locale || undefined),
      onToast, {commandFailure:windowBar?.commandFailure});
    library.set(press, null);
    if (!current()) return;
    const app = 'so.tilo.browser';
    const resource = press.resource;
    if (parseTargetApp(press, resolvedAppId) !== app || resource !== 'tl:so.tilo.browser:root-hh26i3w2') {
      void warn(failedInvocation('Library unavailable', 'not-offered'));
      return;
    }
    // Visibility governs presentation, not ownership of a submitted write.
    // Never transfer a pending filter to a newly visible opening.
    if (issuedLibrary && (issuedLibrary.unknown || !issuedLibrary.current() ||
        (!filter && issuedLibrary.section && lastSection?.current() && lastSection.section === press.argument?.section))) {
      void warn(failedInvocation('Library pending', 'unanswered'));
      return;
    }
    const intent = {current, section:press.argument?.section, superseded:false};
    const generation = libraryFailure;
    if (filter) {
      if (previous?.current()) previous.superseded = true;
      lastFilter = intent;
    } else {
      // A queued switch makes returning to the issued section a new choice.
      lastSection = intent;
    }
    let dispatched;
    // Enter at the normal batch position. Only Library commands depend on
    // the previous Library receipt. A page Find can proceed once we dispatch.
    library.set(press, () => {
      if (intent.superseded || !current()) return;
      const prior = libraryTail;
      const started = new Promise(resolve => { dispatched = resolve; });
      const done = (prior ? prior.then(run) : run()).finally(() => {
        dispatched();
        if (libraryTail === done) libraryTail = null;
      });
      libraryTail = done;
      if (!prior) return started;
    });
    async function run() {
      if (!current() || intent.superseded || generation !== libraryFailure) return;
      if (issuedLibrary) return warn(failedInvocation('Library pending', 'unanswered'));
      try {
        const target = await client.resolveTarget(app, press.action, {resource});
        if (!current() || intent.superseded) return;
        if (target?.provider !== app || target.address?.resource !== resource || target.address.action !== press.action) {
          throw failedInvocation('Library unavailable', 'not-offered');
        }
        if (lastFilter === intent) lastFilter = null;
        issuedLibrary = intent;
        const result = client.invoke(target, press.argument ?? {}, {strict:true});
        dispatched();
        await result;
      } catch (error) {
        // A dependent edit must not land on the previous section after
        // refusal, cancellation or a lost acknowledgement.
        libraryFailure += 1;
        intent.unknown = invocationFailureKind(error) === 'unconfirmed';
        await warn(error);
      } finally {
        if (issuedLibrary === intent) {
          if (!intent.unknown) issuedLibrary = null;
          if (current()) scheduleHydrate(120);
        }
      }
    }
  }

  async function runForwardPressed(pressedList, feedback = feedbackOwner()) {
    if (!Array.isArray(pressedList) || pressedList.length === 0 || !client) return;
    // Any workspace call, failed or not, re-hydrates: a failed call must roll the
    // optimistic WASM state back to what the workspace actually persisted.
    let invokedWorkspace = false;
    for (const p of pressedList) {
      if (!p?.action) continue;
      if (library.has(p)) {
        await library.get(p)?.();
        continue;
      }
      if (p._uploadOwner && (disposed || !currentOwner(p._uploadOwner))) continue;
      if (p._creator && !currentOwner(p._creator)) continue;
      const edit = editOf(p);
      const setting = switches.write(p);
      if (setting && !switches.live(setting)) continue;
      const targetApp = parseTargetApp(p, resolvedAppId || appId);
      const normAction = normalizeActionName(p.action);

      // The shell's beside argument names a specific tab. Resolve it on
      // this desktop before the general split-pane path for app requests.
      if (resolvedAppId === 'so.tilo.shell' && targetApp === 'so.tilo.session' &&
          (['focus', 'close-tab', 'bar-back', 'bar-forward'].includes(normAction) ||
           (normAction === 'open-app' && typeof p.argument?.beside === 'string' && p.argument.beside)) &&
          ((p.workspace && p.workspace !== client.workspace) || onSessionAction?.(p))) continue;

      // Intercept model/permissions settings shortcuts so "More choices in Settings" opens Settings immediately
      if (normAction === 'open-model-settings') {
        if (openModelSettings('models')) continue;
      }
      if (normAction === 'open-permissions-settings') {
        if (openModelSettings('permissions')) continue;
      }

      // session.open(item) carries the published address alone. Keep the
      // caller mounted and let the scoped editor verify the exact document.
      const address = p.argument?.resource;
      const documentLink = targetApp === 'so.tilo.session' && normAction === 'open' &&
        typeof address === 'string' && /^tl:(so\.tilo\.[a-z0-9.-]+):(.+)$/.exec(address);
      if (documentLink && onSplitOpen) {
        const caller = handle;
        const opened = (!p.workspace || p.workspace === client.workspace) &&
          documentLink[2].startsWith('root-') &&
          onSplitOpen({app:documentLink[1], record:documentLink[2]});
        // A slow document read must not stall Stop or the next result.
        // Only its answer and any follow-up actions need a queue slot.
        const finish = ok => enqueueForward(() => handle === caller && answerPendingCall(p.call_id,
          ok ? {ok:true, output:null} : {ok:false, error:'This item is unavailable.'}));
        void Promise.resolve(opened).then(finish, () => finish(false));
        continue;
      }

      // Split-stage open-beside intent from Assistant / Chat / embeds
      if (
        (normAction === 'open-split' || normAction === 'open-beside' || normAction === 'split-open')
        || ((normAction === 'open-app' || normAction === 'open') && (p.argument?.beside || p.argument?.split))
      ) {
        const splitPayload = {
          app: p.argument?.app || p.argument?.slug || p.argument?.id || '',
          resource: p.argument?.resource || '',
          record: p.argument?.record || '',
          section: p.argument?.section || p.argument?.page || '',
          title: p.argument?.title || '',
        };
        if (typeof onSplitOpen === 'function' && onSplitOpen(splitPayload)) {
          continue;
        }
        if (typeof onSessionAction === 'function' && onSessionAction({action: 'open-split', argument: splitPayload})) {
          continue;
        }
      }

      // Local shell UI state actions (e.g. launcher_query, close_launcher) stay in-process
      if (targetApp === 'so.tilo.shell' || targetApp === 'tl:so.tilo.shell') {
        continue;
      }

      async function answerPendingCall(callId, payload) {
        if (!callId || !engine || handle == null || disposed) return;
        if (typeof engine.mod.web_answer_call !== 'function') return;
        try {
          const ans = JSON.parse(engine.mod.web_answer_call(handle, String(callId), JSON.stringify(payload)));
          if (disposed) return;
          if (ans.ok) {
            if (typeof ans.body === 'string') applyWebBody(ans.body);
            const followUp = Array.isArray(ans.pressed) ? ans.pressed : [];
            // Finish this call inside its queue slot. Enqueuing behind ourselves would
            // leave this call and every later press waiting on each other.
            if (followUp.length > 0) await runForwardPressed(followUp, feedback);
          } else if (ans.message) {
            console.error(`tilolang-web answer_call ${callId} failed:`, ans.message);
            onToast(formatFriendlyError(p.action, ans.message));
          }
        } catch (err) {
          console.error(`tilolang-web answer_call ${callId} threw:`, err);
        }
      }

      if (p._copy) {
        const result = await p._copy;
        await answerPendingCall(p.call_id, result);
        if (!disposed) onToast(result.ok ? 'Copied to clipboard' : result.error);
        continue;
      }

      if (normAction === 'issue-invitation' && (targetApp === 'so.tilo.device' || targetApp === 'desktop' || resolvedAppId === 'so.tilo.settings')) {
        lastInviteState = {link: '', ticket: ''};
        setReading('session:invite', lastInviteState);
        try {
          const link = await issueWorkspaceInvitation(client, p.argument);
          if (disposed) return;
          lastInviteState = {link, ticket: ''};
          setReading('session:invite', lastInviteState);
          await answerPendingCall(p.call_id, {ok: true, output: {link}});
          invokedWorkspace = true;
        } catch (err) {
          if (disposed) return;
          const friendly = formatFriendlyError(p.action, err?.message ?? err);
          await answerPendingCall(p.call_id, {ok: false, error: friendly});
          onToast(friendly);
        }
        continue;
      }

      // Bridge `settings.set_mode` & `settings.set_accent` live to `document.documentElement`
      if (targetApp === 'so.tilo.settings.sections' && normAction === 'set-mode') {
        const rawMode = String(p.argument?.mode ?? p.argument?.value ?? 'automatic').trim().toLowerCase();
        const mode = rawMode === 'light' || rawMode === 'dark' || rawMode === 'automatic' || rawMode === 'system'
          ? (rawMode === 'system' ? 'automatic' : rawMode)
          : 'automatic';
        onSessionAction?.({action: 'set-theme-mode', argument: {mode}});
        setReading('settings/appearance', switches.preview({mode}));
        if (typeof client.hasAction === 'function' && await client.hasAction('so.tilo.settings.sections', 'set-mode')) {
          try { await client.invoke('so.tilo.settings.sections', 'set-mode', {mode}); } catch {}
        }
        await answerPendingCall(p.call_id, {ok: true, output: null});
        continue;
      }
      if (targetApp === 'so.tilo.settings.sections' && normAction === 'set-accent') {
        const accent = p.argument?.accent ?? p.argument?.value ?? null;
        applyAccentToken(doc, accent);
        setReading('settings/appearance', switches.preview({accent: accent || null}));
        if (typeof client.hasAction === 'function' && await client.hasAction('so.tilo.settings.sections', 'set-accent')) {
          try { await client.invoke('so.tilo.settings.sections', 'set-accent', {accent}); } catch {}
        }
        await answerPendingCall(p.call_id, {ok: true, output: null});
        continue;
      }

      // Bridge `session.rename`, `session.leave_workspace`, `session.delete_workspace`
      if (targetApp === 'so.tilo.session' && normAction === 'rename') {
        const newName = String(p.argument?.name ?? '').trim();
        if (!newName) {
          const msg = 'Enter workspace name';
          await answerPendingCall(p.call_id, {ok: false, error: msg});
          onToast(msg);
          continue;
        }
        try {
          if (typeof client.hasAction === 'function' && await client.hasAction('tilo.workspace', 'rename')) {
            await client.invoke('tilo.workspace', 'rename', {name: newName});
          } else if (typeof client.hasAction === 'function' && await client.hasAction('tilo.workspace', 'name')) {
            await client.invoke('tilo.workspace', 'name', {name: newName});
          } else {
            await client.invoke('tilo.workspace', 'rename', {name: newName});
          }
          invokedWorkspace = true;
          client.peer?.noteWorkspaceName?.(newName);
          onSessionAction?.({action: 'rename-workspace', argument: {workspace: p.argument?.workspace || client.workspace, name: newName}});
          await answerPendingCall(p.call_id, {ok: true, output: {name: newName}});
        } catch (err) {
          if (disposed) return;
          const friendly = formatFriendlyError(p.action, err?.message ?? err);
          await answerPendingCall(p.call_id, {ok: false, error: friendly});
          onToast(friendly);
        }
        continue;
      }
      if (targetApp === 'so.tilo.session' && normAction === 'leave-workspace') {
        try {
          const ws = p.argument?.workspace || client.workspace;
          if (typeof client.hasAction === 'function' && await client.hasAction('tilo.workspace', 'leave')) {
            await client.invoke('tilo.workspace', 'leave', {workspace: ws});
          } else if (typeof client.peer?.membership?.remove === 'function' && client.peer?.userPublicKey) {
            await client.peer.membership.remove(client.peer.userPublicKey);
          } else {
            await client.invoke('tilo.workspace', 'leave', {workspace: ws});
          }
          invokedWorkspace = true;
          onSessionAction?.({action: 'leave-workspace', argument: {workspace: ws}});
          await answerPendingCall(p.call_id, {ok: true, output: null});
        } catch (err) {
          if (disposed) return;
          const friendly = formatFriendlyError(p.action, err?.message ?? err);
          await answerPendingCall(p.call_id, {ok: false, error: friendly});
          onToast(friendly);
        }
        continue;
      }
      if (targetApp === 'so.tilo.session' && normAction === 'delete-workspace') {
        try {
          const ws = p.argument?.workspace || client.workspace;
          if (typeof client.hasAction === 'function' && await client.hasAction('tilo.workspace', 'delete')) {
            await client.invoke('tilo.workspace', 'delete', {workspace: ws});
          } else if (typeof client.hasAction === 'function' && await client.hasAction('tilo.host', 'delete-workspace')) {
            await client.invoke('tilo.host', 'delete-workspace', {workspace: ws});
          } else {
            await client.invoke('tilo.workspace', 'delete', {workspace: ws});
          }
          invokedWorkspace = true;
          onSessionAction?.({action: 'delete-workspace', argument: {workspace: ws}});
          await answerPendingCall(p.call_id, {ok: true, output: null});
        } catch (err) {
          if (disposed) return;
          const friendly = formatFriendlyError(p.action, err?.message ?? err);
          await answerPendingCall(p.call_id, {ok: false, error: friendly});
          onToast(friendly);
        }
        continue;
      }

      // Intercept session navigation and shell overlay/device actions (`so.tilo.session`, `so.tilo.device`, `desktop`)
      if (
        (
          (targetApp === 'so.tilo.session' && (SESSION_OPEN_ACTIONS.has(p.action) || SESSION_OPEN_ACTIONS.has(normAction) || normAction === 'switch-workspace' || normAction === 'workspace-settings' || normAction === 'search' || normAction === 'choose-search-row' || normAction === 'filter-search'))
          || ((targetApp === 'so.tilo.device' || targetApp === 'desktop') && (normAction === 'show-surface' || normAction === 'hide-surface' || normAction === 'close-surface' || normAction === 'set-spotlight' || normAction === 'search' || normAction === 'show-invite'))
          || (targetApp === 'so.tilo.settings.sections' && normAction === 'learn-control-hint')
        )
        && typeof onSessionAction === 'function'
      ) {
        try {
          if (onSessionAction(p)) continue;
        } catch (err) {
          console.error('session action handler error:', err);
        }
      }

      // Route Chat voice channel join/leave/mute to `voiceController`
      if (
        (normAction === 'join-call' || normAction === 'leave-call' || normAction === 'mute-call')
        && (targetApp === 'so.tilo.chat' || resolvedAppId === 'so.tilo.chat')
      ) {
        if (normAction === 'join-call' && typeof voiceController?.joinChannel === 'function') {
          try {
            await voiceController.joinChannel({
              app: 'so.tilo.chat',
              record: p.resource || '',
              label: p.argument?.name || p.argument?.label || 'Voice channel',
            });
          } catch (err) {
            onToast(`Voice channel: ${err?.message ?? err}`);
          }
        } else if (normAction === 'leave-call' && typeof voiceController?.leave === 'function') {
          try {
            await voiceController.leave();
          } catch (err) {
            onToast(`Leave call: ${err?.message ?? err}`);
          }
        } else if (normAction === 'mute-call' && typeof voiceController?.setMuted === 'function') {
          try {
            voiceController.setMuted(Boolean(p.argument?.on));
          } catch (err) {
            onToast(`Mute: ${err?.message ?? err}`);
          }
        }
        continue;
      }

      // Bridge content downloads from apps/tl/files
      if (normAction === 'download' && (p.argument?.content || p.argument?.ref)) {
        await triggerDownload(p.argument.content || p.argument.ref, p.argument.name || p.argument.filename);
        continue;
      }

      // A provider can take twenty seconds to answer. Keep Cancel and
      // the draft responsive, then resume only this window's waiting view.
      if (targetApp === 'tilo.models' && normAction === 'wait-sign-in') {
        const attempt = {id:p.argument?.signIn ?? p.argument?.sign_in, workspace:client.workspace, handle};
        modelSignIn = attempt;
        const finish = result => enqueueForward(async () => {
          if (disposed || handle !== attempt.handle || client.workspace !== attempt.workspace) return;
          if (modelSignIn !== attempt) {
            // Release the suspended handler without running its continuation.
            await answerPendingCall(p.call_id, {ok:false});
            return;
          }
          modelSignIn = null;
          if (result?.state !== 'waiting') closeModelPopup(attempt.id);
          await answerPendingCall(p.call_id, {ok:true, output:result});
          if (result?.state === 'done') await hydrateFromWorkspace();
        });
        void client.invoke(targetApp, p.action, p.argument ?? {}).then(
          out => finish(unwrapActionOutput(out)),
          () => finish({state:'failed', reason:'Sign-in unavailable'}),
        );
        continue;
      }

      if (targetApp === 'tilo.models' && normAction === 'cancel-sign-in') {
        const id = p.argument?.signIn ?? p.argument?.sign_in;
        if (modelSignIn?.id === id) modelSignIn = null;
        closeModelPopup(id);
      }

      // OAuth / device-code sign-in flow (`Sign in with ChatGPT`, `Sign in with GitHub Copilot`, accounts)
      if (normAction === 'begin-sign-in' && (targetApp === 'tilo.models' || targetApp === 'tilo.accounts')) {
        try {
          const out = await client.invoke(
            targetApp,
            p.action,
            p.argument ?? {},
            p.resource ? {resource: p.resource} : {},
          );
          invokedWorkspace = true;
          if (disposed) {
            p._signInTab?.close();
            return;
          }
          const data = unwrapActionOutput(out);
          await answerPendingCall(p.call_id, {ok:true, output:data});
          const page = data?.page ?? data?.open ?? data?.url;
          if (page && p._signInTab && !p._signInTab.closed) {
            const url = new URL(page);
            if (url.protocol === 'https:' || (url.protocol === 'http:' && url.hostname === '127.0.0.1')) {
              p._signInTab.location.replace(url.href);
              const id = data?.signIn ?? data?.sign_in;
              if (targetApp === 'tilo.models' && id) {
                closeModelPopup(modelPopup?.id);
                modelPopup = {id, tab:p._signInTab};
              }
            } else p._signInTab.close();
          } else if (!page) p._signInTab?.close();
        } catch (err) {
          p._signInTab?.close();
          if (disposed) return;
          console.error(`tilolang-web sign-in ${targetApp} failed:`, err);
          const friendly = formatFriendlyError(p.action, err?.message ?? err);
          await answerPendingCall(p.call_id, {ok: false, error: friendly});
          onToast(friendly);
        }
        continue;
      }

      // Local-only UI navigation actions in Shell and Settings should not be forwarded as workspace mutations
      if (
        (targetApp === 'so.tilo.shell' && (normAction === 'launcher-query' || normAction === 'choose-launcher-row' || normAction === 'open-launcher' || normAction === 'close-launcher'))
        || (targetApp === 'so.tilo.settings' && (normAction === 'open-pane' || normAction === 'select-pane'))
      ) {
        await answerPendingCall(p.call_id, {ok: true, output: null});
        continue;
      }

      const provisionalAddr = p.opens && p.provisional
        ? toPublishedResourceAddress(targetApp, p.provisional)
        : '';
      const resourceParams = Array.isArray(p.resource_params) ? p.resource_params : [];
      if (
        (p.resource && failedProvisionals.has(p.resource))
        || referencesFailedProvisionalArgs(p.argument, resourceParams, failedProvisionals)
      ) {
        await answerPendingCall(p.call_id, {ok: false, error: 'Resource creation failed'});
        continue;
      }

      const invokeArg = remapProvisionalArgs(p.argument ?? {}, resourceParams, provisionalMap);
      const invokeResource = p.resource && provisionalMap.has(p.resource)
        ? provisionalMap.get(p.resource)
        : (p.resource || '');

      const options = pressOptions(resolvedAppId, p, invokeResource);
      let completedCalculation = false;
      const displayFailure = () => feedback(p, null,
        () => localeMessagesSoon(1500, globalThis, locale || undefined), onToast,
        {options, kind:'calculator-display'});
      try {
        // A turn's controls address one workspace invocation, even when
        // the action was declared by the host package.
        const invocation = p.provider === 'tilo.invocations';
        if (invocation && (!p.workspace || p.workspace !== client.workspace || !p.resource)) {
          throw new Error('Open this conversation in its original workspace.');
        }
        // Only this instance can consume the private draft made on open.
        // The host gets the typed action's words and files on its exact
        // receiver, never text taken from whichever editor has focus.
        const target = p._composer?.target;
        if (p._composer?.session && !sameSession(p._composer.session)) continue;
        if (p._question && !sameSession(p._question)) {
          finishQuestion(p._question, false);
          continue;
        }
        if (target) {
          const draft = invokeArg.draft;
          if (target.provider !== targetApp || target.address.resource !== invokeResource
              || target.address.action !== p.action || draft?.app !== targetApp
              || draft.kind !== 'tl.so.tilo.chat.Draft' || !draft.id
              || toPublishedResourceAddress(targetApp, draft.id) !== p._composer.record) {
            throw new Error('The conversation changed. Check your draft.');
          }
        }
        if (p._startAssistant && !sameSession(p._startAssistant)) continue;
        const out = invocation
          ? await client.invoke({provider:p.provider, address:{resource:p.resource, action:p.action}}, invokeArg)
          : p._note
          ? await invokeParagraph(p, invokeResource)
          : edit && !documentView
          ? await invokeText(edit, p, invokeResource)
          : target
            ? await client.invoke(target, {...invokeArg, draft: null})
            : await client.invoke(targetApp, p.action, invokeArg, options);
        // A later presentation or read error cannot undo a successful receipt.
        completedCalculation = lookupFor(options, p) === 'matched';
        if (setting && !switches.live(setting)) continue;
        // Dispatch completion alone never establishes the stored value.
        switches.finish(setting, false);
        if (invocation && !disposed) activity?.changed([{app:p.provider, record:p.resource}]);
        invokedWorkspace = true;
        if (disposed) return;
        if (edit && textDrafts.get(edit.control) === edit) {
          readingEdits?.add(edit);
          textDrafts.delete(edit.control);
          if (edit === noteDraft) noteDraft = null;
          // A peer's edit may have rendered behind the unconfirmed draft.
          lastRenderedHtml = '';
        }
        if (edit && sendingEdits.delete(edit)) updateLeaveWarning();
        if (p._creator && !currentOwner(p._creator)) continue;
        if (p._question) finishQuestion(p._question, true);
        const createdResources = Array.isArray(out?.resources)
          ? out.resources.filter(r => typeof r === 'string' && r.trim())
          : [];
        // A completed Find returns the page's Answer, even on refusal.
        // Report the page outcome without changing the receipt or exposing its message.
        if (!invocation && resolvedAppId === 'so.tilo.browser' && targetApp === resolvedAppId &&
            (normAction === 'find-in-page' || normAction === 'find-page-text') &&
            directPressFeedback(p, setting) && out?.value?.ok === false) {
          const code = out.value.code;
          const kind = code === 'refused' ? 'find-refused' : code === 'cancelled' ? 'cancelled' : 'find-failed';
          void feedback(p, null, () => localeMessagesSoon(1500, globalThis, locale || undefined), onToast, {kind});
        }
        const data = unwrapActionOutput(out);
        if (p._startAssistant) await finishAssistant(p._startAssistant, data?.agent);
        const receiver = provisionalAddr ? createdReceiver(targetApp, out?.resources, data) : null;
        if (receiver) provisionalMap.set(provisionalAddr, receiver);
        else if (provisionalAddr) {
          failedProvisionals.add(provisionalAddr);
          onToast('The new item couldn’t be identified. Copy your draft before leaving.');
        }
        const callOutput = createdResources.length > 0
          ? {value: data, resources: createdResources}
          : data;
        await answerPendingCall(p.call_id, {ok: true, output: callOutput});
        if (p._startAssistant?.text) await sendOpeningQuestion(p._startAssistant, data.agent, answerPendingCall);
        if (!p.call_id && (!provisionalAddr || receiver) && createdResources.length > 0 && !disposed && engine && handle != null) {
          const stillOnCreated = p._navEpoch == null || navEpoch === p._navEpoch;
          const savedDraft = await hydrateCreated(stillOnCreated && receiver
            ? findRecordControl(provisionalAddr) : null);
          if (disposed) return;
          if (p._creator && !currentOwner(p._creator)) continue;
          const canOpenMade = !p.opens || p._navEpoch == null || navEpoch === p._navEpoch;
          if (canOpenMade && typeof engine.mod.web_act === 'function') {
            try {
              const shown = JSON.parse(engine.mod.web_act(handle, JSON.stringify({
                kind: 'show_made',
                resources: receiver ? [receiver] : createdResources,
                opens: Boolean(p.opens),
              })));
              if (disposed) return;
              if (shown.ok) {
                if (typeof shown.body === 'string') applyWebBody(shown.body);
                const pending = savedDraft && textDrafts.get(savedDraft.control);
                if (savedDraft && !refusedEntries.has(savedDraft.control) && receiver && p.opens
                    && (pending || savedDraft.value || savedDraft.focused)) {
                  const nextEl = findRecordControl(receiver, savedDraft.control);
                  if (nextEl) {
                    // Only the exact queued edit follows the assigned receiver.
                    // A plain local draft still needs its first action.
                    if (pending) {
                      textDrafts.delete(savedDraft.control);
                      pending.control = nextEl;
                      // Keep the original address for the action's binding
                      // check, even after the visible record is promoted.
                      pending.visibleRecord = nextEl.dataset.record;
                      textDrafts.set(nextEl, pending);
                    }
                    if ((pending || savedDraft.value) && nextEl.value !== savedDraft.value) {
                      nextEl.value = savedDraft.value;
                      if (nextEl.dataset.k && !pending) sendWebCmd({
                        kind: 'edit',
                        level: nextEl.dataset.lvl || 'root',
                        key: nextEl.dataset.k,
                        text: savedDraft.value,
                        mode: nextEl.dataset.bind || nextEl.dataset.a || 'edit',
                      });
                    }
                    if (savedDraft.focused && (doc.activeElement === savedDraft.control
                        || (doc.activeElement === doc.body && !savedDraft.control.isConnected))) {
                      nextEl.focus({preventScroll: true});
                      if (
                        savedDraft.selStart != null
                        && savedDraft.selEnd != null
                        && typeof nextEl.setSelectionRange === 'function'
                      ) {
                        nextEl.setSelectionRange(savedDraft.selStart, savedDraft.selEnd, savedDraft.direction);
                      }
                    }
                  }
                }
                const followUp = Array.isArray(shown.pressed) ? shown.pressed : [];
                if (followUp.length > 0) await runForwardPressed(followUp, feedback);
              }
            } catch (showErr) {
              if (completedCalculation) void displayFailure();
              console.warn('tilolang-web show_made failed:', showErr);
            }
          }
        }
      } catch (err) {
        if (completedCalculation) {
          void displayFailure();
          continue;
        }
        if (setting && !switches.live(setting)) continue;
        invokedWorkspace = true;
        if (p._creator && !currentOwner(p._creator)) continue;
        if (setting?.range) {
          // A timeout or lost reply can follow a successful write.
          switches.finish(setting, ['denied', 'refused', 'forbidden', 'permission-denied',
            'not-offered', 'unknown-action', 'not-supported'].includes(err?.code));
        } else if (setting) switches.finish(setting, isAuthoritativeAccessRefusal(err) ||
          ['not-offered', 'unknown-action', 'not-supported'].includes(err?.code) ||
          /not offered|not available|no such action|not supported|action .* unavailable/i.test(err?.message ?? ''));
        if (provisionalAddr && p.opens) {
          failedProvisionals.add(provisionalAddr);
        }
        if (disposed) return;
        if (p._question) finishQuestion(p._question, false);
        if (!p._composer?.session || sameSession(p._composer.session)) restoreSubmission(p._composer ?? p._entry);
        if (edit) {
          refuseNote(edit);
          continue;
        }
        const commandFailure = targetApp === 'so.tilo.browser' ? windowBar?.commandFailure : null;
        if (directPressFeedback(p, setting)) {
          void feedback(p, err, () => localeMessagesSoon(1500, globalThis, locale || undefined), onToast, {commandFailure, options});
          continue;
        }
        console.error(`tilolang-web invoke ${targetApp} ${p.action} failed:`, err);
        const friendly = commandFailure?.(p, err) ?? formatFriendlyError(p.action, err?.message ?? err);
        await answerPendingCall(p.call_id, {ok: false, error: friendly});
        if (setting && !switches.owns(setting)) continue;
        if (p._question && sameSession(p._question)) {
          sendFailure?.close?.();
          sendFailure = onToast({title: 'Message not sent', body: friendly});
        } else if (!surface.querySelector('.w-notice')) onToast(friendly);
      } finally {
        if (p._startAssistant) {
          startingAssistant = null;
          void labelFirstSend();
        }
      }
    }
    if (invokedWorkspace) scheduleHydrate(120);
  }

  /** Previously hydrated workspace document keys per watched app, used to forget revoked docs. */
  const hydratedDocKeys = new Map();
  function flushPendingEditPressed() {
    clearTimeout(editForwardTimer);
    editForwardTimer = null;
    clearTimeout(typingDeadline);
    typingDeadline = null;
    if (pendingEditPressed.length > 0) {
      const batch = pendingEditPressed;
      pendingEditPressed = [];
      void forwardPressed(batch);
    }
  }

  function connectedEditor(draft) {
    return !draft.sequence.withdrawn && draft.person && draft.workspace && sameSession(draft)
      && draft.peer.resourceScope?.workspace === draft.workspace
      && draft.peer.actions === draft.actions && !draft.actions?.retired?.aborted;
  }

  // An absolute field write is one edit from the control bound to that
  // receiver. A call or command that happens to carry text isn't one.
  function boundText(p, control) {
    // A linked document has its own restricted action client. Keep its
    // existing catalogue checks and forwarding, outside workspace batching.
    if (!client?.peer || !client.resolveTarget || !control?.matches(recordEditor) || p?.action !== 'edit-text'
        || p.opens || p.call_id != null || p.provider || p.resource_params?.length
        || parseTargetApp(p, resolvedAppId) !== resolvedAppId
        || !p.resource?.startsWith(`tl:${resolvedAppId}:`) || !p.resource.includes('/')
        || p.resource !== toPublishedResourceAddress(resolvedAppId, control.dataset.record)
        || !control.dataset.field || p.argument?.field !== control.dataset.field
        || p.argument.value !== control.value || Object.keys(p.argument).length !== 2) return null;
    const {peer, workspace} = client;
    const previous = textDrafts.get(control);
    const draft = {peer, workspace, person:peer.userPublicKey, actions:peer.actions, control,
      field:control.dataset.field, record:control.dataset.record,
      sequence:previous?.sequence ?? {refused:false}};
    textDrafts.set(control, draft);
    return draft;
  }

  async function invokeText(draft, p, resource) {
    if (draft.sequence.refused || !connectedEditor(draft)) throw new Error(unsavedNote);
    const target = await client.resolveTarget(resolvedAppId, p.action, {resource});
    if (!connectedEditor(draft) || target?.provider !== resolvedAppId
        || target.address?.resource !== resource || target.address.action !== p.action) {
      throw new Error(unsavedNote);
    }
    return client.invoke(target, p.argument);
  }

  function queueEditPressed(pressedList, editor) {
    if (!Array.isArray(pressedList) || pressedList.length === 0) return;
    const p = pressedList.length === 1 && pressedList[0];
    const text = boundText(p, editor);
    if (text) textActions.set(p, text);
    const typing = p?._note || text;
    if (typing?.sequence.refused) return;
    pendingEditPressed = mergePendingEdits(pendingEditPressed, pressedList);
    if (typing || guardingEdits) updateLeaveWarning();
    clearTimeout(editForwardTimer);
    // Debounce ordinary typing, with a bound even when the person never
    // pauses. Commands and unbound controls keep their normal timing.
    if (typing) typingDeadline ??= setTimeout(flushPendingEditPressed, 2000);
    editForwardTimer = setTimeout(flushPendingEditPressed, typing ? 500 : 150);
  }

  /** Pull real Automerge CRDT documents from the live workspace (including `use`d deps) and hydrate the `.tl` instance. */
  async function hydrateFromWorkspace({force = false} = {}) {
    if (!engine || handle == null || disposed || !client || watchedApps.size === 0) return;
    if (typeof engine.mod.web_hydrate !== 'function') return;
    const generation = ++noticeGeneration;
    const epoch = navEpoch;
    const page = handle;
    if (hydrating) {
      if (force) hydrateQueued = {force};
      else hydrateQueued ??= {};
      if (force && hydratePromise) {
        await hydratePromise;
        if (!disposed && hydratePromise) await hydratePromise;
      }
      return;
    }
    hydrating = true;
    const run = (async () => {
      try {
        const owner = client.peer && editorOwner();
        const obsolete = () => disposed || (owner && !currentOwner(owner));
        const readingDate = dateEdit;
        const dateReceipt = readingDate?.receipt;
        readingEdits = new Set();
        const {byId, forget, commit} = await collectWorkspaceRecords({
          resolvedAppId,
          watchedApps,
          client,
          hydratedDocKeys,
        });
        if (obsolete()) return;
        if (!documentView && typeof engine.mod.web_set_reading === 'function') {
          await hydratePlatformReadings({
            engine,
            handle,
            client,
            applyWebBody,
            onToast,
            isDisposed: obsolete,
            // Translation must never hold up rendering or outlive the requesting view.
            onReadFailure(resource, error) {
              const record = activeRecordControl()?.dataset.record;
              const current = () => !obsolete() && generation === noticeGeneration
                && epoch === navEpoch && page === handle && record === activeRecordControl()?.dataset.record;
              if (!current()) return;
              void localeMessagesSoon(1500, globalThis, locale || undefined).then(messages => {
                if (current()) onToast(workspaceReadFailure(resource, error, messages));
              });
            },
            inviteState: lastInviteState,
            settingReading: resolvedAppId === 'so.tilo.settings' && client.peer
              ? record => switches.reading(record, {epoch:navEpoch, handle, peer:client.peer,
                person:client.peer.userPublicKey, workspace:client.workspace})
              : undefined,
          });
        }
        if (obsolete()) return;
        if (byId.size === 0 && forget.length === 0) {
          commit();
          documentView?.changed(null);
          return;
        }
        // A passage is relative to the bridge's current text. A stale
        // snapshot can rewind it even when native Undo keeps the DOM intact.
        // Once the control leaves this view it cannot hold back the next
        // record. Absolute writes need only protect their own native value.
        if (!force && !forget.length) {
          const live = draft => draft && !draft.sequence.refused && connectedEditor(draft)
            && surface.contains(draft.control) && draft.control.dataset.record === (draft.visibleRecord ?? draft.record)
            && draft.control.dataset.field === draft.field;
          if (live(noteDraft)) return;
          // Completion already scheduled a refresh. If it raced this read,
          // keep a fresh one queued even if the debounce timer already fired.
          if ([...readingEdits].some(live)) {
            hydrateQueued ??= {};
            return;
          }
        }
        if (forget.length) replyModels?.clear();
        const beforeForget = forget.length
          ? [...surface.querySelectorAll(recordEditor)].map(field => textDrafts.get(field)).filter(Boolean)
          : [];
        const docsPairs = [...byId.values()].map(rec => [rec.id, rec.document]);
        const payload = forget.length > 0 ? {documents: docsPairs, forget} : docsPairs;
        const res = JSON.parse(
          engine.mod.web_hydrate(handle, JSON.stringify(payload)),
        );
        if (disposed) return;
        if (!res.ok) {
          console.warn(`tilolang-web web_hydrate ${appDir} refused:`, res.message || res.error);
        } else {
          commit();
          documentReady = Boolean(documentView && byId.size && !hydrateQueued);
          if (typeof res.body === 'string') {
            const staleDate = readingDate && readingDate === dateEdit && readingDate.receipt !== dateReceipt;
            const reconcileDate = readingDate && readingDate === dateEdit && !staleDate
              && !readingDate.pending && readingDate.receipt;
            applyWebBody(res.body, {staleDate, reconcileDate, force:Boolean(reconcileDate)});
            if (reconcileDate) delete readingDate.receipt;
            if (staleDate) hydrateQueued ??= {};
          }
          for (const draft of beforeForget) {
            if (!surface.contains(draft.control)) draft.sequence.withdrawn = true;
          }
          if (beforeForget.length && guardingEdits) updateLeaveWarning();
          replyModels?.hydrated();
        }
      } catch (err) {
        console.warn(`tilolang-web hydrate ${appDir} failed:`, err);
      } finally {
        hydrating = false;
        readingEdits = null;
        if (hydratePromise === run) hydratePromise = null;
        if (hydrateQueued && !disposed) {
          const next = hydrateQueued;
          hydrateQueued = null;
          void hydrateFromWorkspace(next);
        }
      }
    })();
    hydratePromise = run;
    await run;
  }

  /** Cursor anchor for right-click `.w-ctx-popup` menus, cleared on close/toggle. */
  let ctxMenuAnchor = null;

  // The catalogue owns its scroll. Moving through models must leave the
  // document and the draft where they are, including in a zoomed window.
  function revealChoice(choice, center = false) {
    const list = choice.closest('.w-popover-body > .w-col > .w-scroll, .w-popover-body');
    if (!list || list.scrollHeight <= list.clientHeight) return;
    const clip = list.getBoundingClientRect();
    const scale = clip.height / list.offsetHeight;
    if (!scale) return;
    const item = choice.getBoundingClientRect();
    const start = (item.top - clip.top) / scale;
    const end = (item.bottom - clip.top) / scale;
    const top = parseFloat(doc.defaultView.getComputedStyle(list).scrollPaddingTop) || 0;
    const bottom = list.clientHeight - 3;
    // When there is only room for one model below a pinned provider,
    // avoid leaving a fragment of the preceding description above it.
    if (center && top && bottom - top < 2 * (end - start)) {
      list.scrollTop += start - top;
      return;
    }
    if (start >= top && end <= bottom) return;
    const to = center && end - start < bottom - top ? (start + end - top - bottom) / 2
      : start < top || end - start > bottom - top ? start - top : end - bottom;
    list.scrollTop += to;
  }

  // Like a native choice list, typing moves focus without committing.
  // Scope the prefix to the open panel so it never follows a later picker.
  const choicePrefixes = new WeakMap();
  function typedChoice(ev, popup, choices, at) {
    const last = choicePrefixes.get(popup);
    const letter = ev.key.toLocaleLowerCase();
    const prefix = last && ev.timeStamp - last.time < 750 ? last.text : '';
    // A window title or model ID may start with a shared project or provider.
    const match = (text, first) => {
      for (let i = 0; i < choices.length; i++) {
        const row = choices[(first + i) % choices.length];
        const name = (row.querySelector('.w-row-title') ?? row).textContent.trim().toLocaleLowerCase();
        // Catalogue IDs often use provider/model-version or model:variant.
        // Keep the punctuation searchable when typing the full ID too.
        for (let pos = name.indexOf(text); pos !== -1; pos = name.indexOf(text, pos + 1)) {
          if (!pos || /[\s/_.:-]/u.test(name[pos - 1])) return row;
        }
      }
    };
    let text = prefix + letter;
    let choice = match(text, prefix ? Math.max(0, at) : at + 1);
    if (!choice && prefix) {
      text = letter;
      choice = match(text, at + 1);
    }
    if (!choice) {
      choicePrefixes.delete(popup);
      return;
    }
    choicePrefixes.set(popup, {text, time:ev.timeStamp});
    return choice;
  }
  function moveChoice(ev) {
    if (ev.altKey || ev.metaKey || ev.ctrlKey ||
        !ev.target.matches('button[data-a=menu_toggle], .w-list-row[data-ev=activate]')) return;
    const wrap = ev.target.closest('.w-docked-foot .w-menu-wrap.open');
    const popup = wrap?.querySelector(':scope > .w-popover-body');
    if (!popup) return;
    const across = ev.key === 'ArrowLeft' || ev.key === 'ArrowRight';
    const arrows = across || ['ArrowDown','ArrowUp','Home','End'].includes(ev.key);
    if (arrows ? ev.shiftKey : ev.key.length !== 1 || !ev.key.trim()) return;
    const choices = [...popup.querySelectorAll('.w-list-row[data-ev=activate][tabindex="0"]')];
    if (!choices.length) return;
    const at = choices.indexOf(ev.target);
    let choice;
    if (arrows) {
      choicePrefixes.delete(popup);
      // In a short touch pane four choices can share two rows. Follow
      // their visible positions, including when the text runs right to left.
      const group = choices[0].parentElement;
      const paired = choices.length === 4 && group.parentElement === popup &&
        doc.defaultView.getComputedStyle(group).display === 'grid';
      if (across && (!paired || at < 0)) return;
      const down = ev.key === 'ArrowDown';
      const step = (down ? 1 : -1) * (paired ? 2 : 1);
      if (across) {
        const rtl = group.matches(':dir(rtl)');
        const column = (ev.key === 'ArrowRight') !== rtl ? 1 : 0;
        choice = choices[at - at % 2 + column];
      } else {
        choice = ev.key === 'Home' ? choices[0] : ev.key === 'End' ? choices.at(-1)
          : at >= 0 ? choices[(at + step + choices.length) % choices.length]
          : choices.find(item => item.classList.contains('selected')) ?? choices.at(down ? 0 : -1);
      }
    } else {
      choice = typedChoice(ev, popup, choices, at);
      if (!choice) return;
    }
    ev.preventDefault();
    choice.focus({preventScroll:true});
    revealChoice(choice);
  }

  // Only open panels need geometry tracking. A draft can wrap or a reply
  // can scroll under the header without another app render.
  const panels = new Map();
  function watchPanel(popover, pane, row) {
    const draft = !!popover.closest('.w-docked-foot');
    const composer = draft && row.matches('.w-row:has(> textarea.w-rich-input) + .w-row')
      ? row.parentElement : null;
    const viewport = doc.defaultView.visualViewport;
    let listHeight, chosenScroll, placedBelow, settle;
    const place = () => {
      const area = pane.getBoundingClientRect();
      // In landscape the tools sit alongside the field. The whole composer
      // then positions the popup, even as the field grows to several lines.
      const base = composer && popover.offsetParent === composer ? composer : row;
      const anchor = base.getBoundingClientRect();
      const offset = viewport?.offsetTop ?? 0;
      const top = Math.max(offset, area.top);
      const bottom = Math.min(offset + (viewport?.height ?? doc.defaultView.innerHeight), area.bottom);
      if (anchor.bottom <= top || anchor.top >= bottom) {
        popover.style.visibility = 'hidden';
        return;
      }
      // Pane edges are viewport coordinates. Keep the panel's constraints
      // in local pixels, including in a zoomed workspace.
      const scale = area.height / pane.offsetHeight || 1;
      const above = (anchor.top - top) / scale - 6;
      const below = (bottom - anchor.bottom) / scale - 6;
      // Include rows hidden inside a scrolled catalogue so growing the
      // pane restores the same panel size as opening it at that size.
      const list = composer ? popover.querySelector(':scope > .w-col > .w-scroll') : null;
      const hidden = list ? list.scrollHeight - list.clientHeight : 0;
      const needed = Math.min(360, popover.scrollHeight + 2 + hidden);
      const flipped = popover.hasAttribute('data-flipped');
      // A shallow catalogue trades the footer for a side rail. Its shorter
      // contents must not make it switch to the smaller side on the next frame.
      const tools = Math.max(above, below) < 164 &&
        list?.parentElement.querySelector(':scope > .w-scroll:first-child + .w-rule + .w-row:last-child');
      const compact = !!tools && tools.childElementCount <= 2 &&
        [...tools.children].every(button => button.matches('button:has(> .tilo-glyph)'));
      // A choice fits below only if it clears the whole composer and
      // the pane edge. Testing against the tool row alone can leave a
      // scrollbar on a single choice even when it fits above the draft.
      const box = composer && base === row ? composer.getBoundingClientRect() : anchor;
      const insetBelow = (box.bottom - anchor.bottom) / scale;
      const insetAbove = (anchor.top - box.top) / scale;
      const edge = composer ? 4 : 0;
      const fitsBelow = below - edge - insetBelow >= needed;
      const fitsAbove = above - edge - insetAbove >= needed;
      const flip = compact ? below > above : draft ? fitsBelow || (!fitsAbove && below > above)
        : fitsAbove && fitsBelow ? flipped : below > above;
      const room = Math.max(0, (flip ? below : above) - edge);
      // Clear the entire draft whenever it fits. On a short screen allow
      // the catalogue to cover the field before hiding choices or actions.
      let clearance = 0;
      if (composer && base === row) {
        const inset = flip ? insetBelow : insetAbove;
        // A scrolling catalogue can give up extra rows to keep the draft
        // readable. Keep room for the heading, two choices and the footer.
        const minimum = list ? Math.min(needed, 220) : needed;
        clearance = Math.max(0, Math.min(inset, room - minimum - 1));
      }
      popover.style.visibility = '';
      popover.toggleAttribute('data-flipped', flip);
      if (composer) {
        // A nested catalogue shrinks to the available height. Its integer
        // scrollHeight can then look like a fit, even with more rows to
        // show. Keep the cap through a resize instead of toggling it off.
        popover.style.setProperty('--draft-clearance', clearance + 'px');
        popover.style.setProperty('--draft-room', Math.floor(room - clearance) + 'px');
        if (list) {
          // Two 44px touch targets stack beside the catalogue when they fit.
          // Below one heading and row, keep the sole selected model in view.
          if (compact) {
            const layout = room < 88 ? 'single' : room < 103 ? 'inline' : 'stack';
            if (popover.dataset.catalogueTools !== layout) popover.dataset.catalogueTools = layout;
          } else popover.removeAttribute('data-catalogue-tools');
          const height = list.clientHeight;
          list.toggleAttribute('data-pin-headings', height >= (compact ? 79 : 96));
        }
        // Flat choices scroll in the panel itself. Model catalogues own
        // a separate viewport so the actions below them stay put.
        const choices = list ?? (popover.querySelector(':scope > .w-col > .w-list-row') ? popover : null);
        // Follow the initial choice through a keyboard resize only while the
        // reader has left the catalogue where we put it. A focused choice
        // takes precedence, but a live patch alone must never scroll it.
        if (choices && choices.clientHeight !== listHeight) {
          const focused = choices.contains(doc.activeElement);
          const untouched = listHeight == null || choices.scrollTop === chosenScroll;
          if (focused) revealChoice(doc.activeElement);
          else if (untouched) {
            const selected = choices.querySelector('.w-list-row.selected');
            if (selected) revealChoice(selected, true);
          }
          chosenScroll = untouched && !focused ? choices.scrollTop : null;
          listHeight = choices.clientHeight;
        }
        // A keyboard can move the picker to the other side of a draft.
        // Settle from its new edge without crossing the text or replaying
        // the opening animation on every resize or live model update.
        if (placedBelow !== undefined && placedBelow !== flip) {
          settle?.cancel();
          if (doc.defaultView.matchMedia('(prefers-reduced-motion: no-preference)').matches &&
              !popover.getAnimations().some(a => a.animationName === 'tilo-panel-enter')) {
            settle = popover.animate([
              {opacity:.65, translate:flip ? '0 -3px' : '0 3px'},
              {opacity:1, translate:'0 0'},
            ], {duration:fadeDuration(popover), easing:'cubic-bezier(.2,.75,.25,1)'});
          }
        }
        placedBelow = flip;
      } else {
        // Avoid changing layout on every pixel of scroll when the panel fits.
        popover.style.maxHeight = room >= needed ? '' : room + 'px';
      }
    };
    const observer = new ResizeObserver(place);
    observer.observe(pane);
    observer.observe(row);
    observer.observe(popover);
    const content = draft ? row.closest('.w-docked-foot') : row.closest('.w-vlist');
    if (content) observer.observe(content);
    viewport?.addEventListener('resize', place);
    viewport?.addEventListener('scroll', place);
    pane.addEventListener('scroll', place, {passive:true});
    return {pane, row, place, dispose() {
      settle?.cancel();
      observer.disconnect();
      viewport?.removeEventListener('resize', place);
      viewport?.removeEventListener('scroll', place);
      pane.removeEventListener('scroll', place);
    }};
  }

  // The rail scrolls independently of the app. A menu positioned relative
  // to its button would be clipped by both the scrollport and the layer.
  // Keep the real menu in its wrapper for events and sequential focus.
  const webRail = appId === 'so.tilo.shell' && container.classList.contains('tilo-web-rail');
  let railMenu;
  function positionRailMenu() {
    const strip = surface.querySelector('.w-layer > :is(.w-col, .w-row):has(> .w-menu-wrap)');
    const vertical = strip?.classList.contains('w-col');
    if (vertical) {
      strip.style.overflowY = 'auto';
      strip.style.overflowX = 'hidden';
      for (const button of strip.children) button.style.flexShrink = '0';
    }
    const menu = strip?.querySelector(':scope > .w-menu-wrap.open > .w-menu-popup[role=menu]');
    if (railMenu && railMenu.menu !== menu) {
      railMenu.events.abort();
      railMenu = null;
    }
    if (!menu) return;
    const wrap = menu.parentElement;
    const trigger = wrap.querySelector('button[data-a=menu_toggle]');
    const place = () => {
      const tr = trigger.getBoundingClientRect();
      const bounds = strip.getBoundingClientRect();
      if (tr.bottom <= bounds.top || tr.top >= bounds.bottom ||
          tr.right <= bounds.left || tr.left >= bounds.right) {
        sendWebCmd({kind:'menu_close'});
        return;
      }
      const {innerWidth, innerHeight} = doc.defaultView;
      Object.assign(menu.style, {
        position:'fixed', width:'max-content', minWidth:'min(196px, 88vw)',
        overflowWrap:'anywhere', overscrollBehavior:'contain',
      });
      const {width, height} = menu.getBoundingClientRect();
      const left = vertical ? tr.right + 6 : tr.left;
      const top = vertical ? tr.top : tr.top - height - 6;
      menu.style.left = Math.max(8, Math.min(left, innerWidth - width - 8)) + 'px';
      menu.style.top = Math.max(8, Math.min(top, innerHeight - height - 8)) + 'px';
    };
    if (!railMenu) {
      const events = new AbortController();
      railMenu = {menu, trigger, events};
      const {signal} = events;
      const dismissOutside = ev => {
        if (!wrap.contains(ev.target)) sendWebCmd({kind:'menu_close'});
      };
      doc.addEventListener('pointerdown', dismissOutside, {capture:true, signal});
      doc.addEventListener('focusin', dismissOutside, {signal});
      // A frame or the browser chrome can take focus without a focusin here.
      doc.defaultView.addEventListener('blur', () => sendWebCmd({kind:'menu_close'}), {signal});
      strip.addEventListener('scroll', place, {passive:true, signal});
      doc.defaultView.addEventListener('resize', place, {signal});
      place();
      menu.querySelector('button:not(:disabled)')?.focus({preventScroll:true});
    } else place();
    return menu;
  }

  // A transformed desktop or canvas becomes the containing block for
  // fixed menus. Both trigger bounds and pointer anchors are viewport
  // coordinates. Convert once, after checking the viewport edges.
  function placeMenu(menu, left, top) {
    const parent = menu.offsetParent;
    if (parent && menu.classList.contains('w-ctx-popup')) {
      const box = parent.getBoundingClientRect();
      if (box.width && box.height) {
        left = (left - box.left) * parent.offsetWidth / box.width - parent.clientLeft + parent.scrollLeft;
        top = (top - box.top) * parent.offsetHeight / box.height - parent.clientTop + parent.scrollTop;
      }
    }
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
  }

  // Keep the menu beside its trigger in the DOM for keyboard navigation,
  // but paint it above transformed windows and clipped toolbar scrollports.
  // Answer actions live inside the scrolling transcript. Flipping from
  // left to right alignment alone can clip both sides on a phone.
  const messageMenu = '.w-msg > .w-row > .w-menu-wrap.open > .w-menu-popup';
  const menuAnchors = new Map();
  function watchMenu(menu, trigger, pointer) {
    const shortcut = trigger?.matches('.w-layer') ? trigger.querySelector(':scope > .w-magnify > button') : null;
    const edge = shortcut && trigger.closest('.w-chrome-body')?.dataset.edge;
    const win = doc.defaultView;
    const events = new AbortController();
    const {signal} = events;
    const viewport = win.visualViewport;
    let frame;
    let clipped = false;
    function place() {
      if (!menu.isConnected) return;
      const rect = trigger?.getBoundingClientRect();
      const x = viewport?.offsetLeft ?? 0, y = viewport?.offsetTop ?? 0;
      const right = x + (viewport?.width ?? win.innerWidth) - 8;
      const bottom = y + (viewport?.height ?? win.innerHeight) - 8;
      if (!pointer && (clipped || !rect?.width || !rect.height || rect.bottom < y ||
          rect.top > bottom + 8 || rect.right < x || rect.left > right + 8)) {
        menu.style.visibility = 'hidden';
        return;
      }
      menu.style.visibility = '';
      if (menu.showPopover && !menu.matches(':popover-open')) {
        menu.popover = 'manual';
        menu.showPopover();
      }
      // A software keyboard can shrink the visual viewport independently
      // of CSS viewport units. Keep the trigger visible and scroll long menus.
      const available = right - x - 8;
      // Centre shortcut actions on the resting slot, not the transient
      // position of a magnified face. A side dock opens into the desktop.
      if (edge && rect) {
        const side = edge === 'leading' || edge === 'trailing';
        const gap = 14;
        // Wrap long window titles before measuring height. On a side dock
        // the space behind the shortcut isn't available to the menu.
        const inward = edge === 'leading' ? right - rect.right - gap : rect.left - gap - x - 8;
        const room = side ? bottom - y - 8 : edge === 'top' ? bottom - rect.bottom - gap : rect.top - y - 8 - gap;
        const across = side ? Math.min(available, Math.max(128, inward)) : available;
        menu.style.setProperty('--menu-width', Math.max(0, across) + 'px');
        menu.style.setProperty('--menu-room', Math.max(0, room) + 'px');
        const width = menu.offsetWidth, height = menu.offsetHeight;
        const cx = rect.left + rect.width / 2, cy = rect.top + rect.height / 2;
        const left = Math.max(x + 8, Math.min(right - width, side
          ? edge === 'leading' ? rect.right + gap : rect.left - width - gap : cx - width / 2));
        const top = Math.max(y + 8, Math.min(bottom - height, side
          ? cy - height / 2 : edge === 'top' ? rect.bottom + gap : rect.top - height - gap));
        menu.style.transformOrigin = Math.max(0, Math.min(width, cx - left)) + 'px ' +
          Math.max(0, Math.min(height, cy - top)) + 'px';
        placeMenu(menu, left, top);
        return;
      }
      menu.style.setProperty('--menu-width', Math.max(0, available) + 'px');
      const width = menu.offsetWidth;
      const rail = !pointer && !trigger.closest('.w-toolbar') && rect.left < x + 64 &&
        rect.width <= 48 && rect.right + width + 8 <= right && rect.top + menu.scrollHeight <= bottom;
      const anchorX = pointer?.x ?? (rail ? rect.right + 8 : rect.left);
      const anchorY = pointer?.y ?? (rail ? rect.top : rect.bottom + 6);
      const above = pointer ? pointer.y : rect.top - 6;
      const belowRoom = bottom - anchorY;
      const aboveRoom = above - y - 8;
      // Keep a reply's menu off the composer when it fits above.
      const needed = menu.scrollHeight + 2;
      const flip = !rail && ((aboveRoom > belowRoom && needed > belowRoom) ||
        (aboveRoom >= needed && menu.matches(messageMenu)));
      menu.style.setProperty('--menu-room', Math.max(0, flip ? aboveRoom : belowRoom) + 'px');
      // Measure the settled bounds so opening motion cannot shift the menu.
      const height = menu.offsetHeight;
      const left = Math.max(x + 8, Math.min(anchorX, right - width));
      const top = Math.max(y + 8, Math.min(flip ? above - height : anchorY, bottom - height));
      const origin = (pointer?.x ?? (rail ? rect.right : rect.left + rect.width / 2)) - left;
      menu.style.transformOrigin = Math.max(0, Math.min(origin, width)) + 'px ' + (flip ? 'bottom' : 'top');
      placeMenu(menu, left, top);
    }
    function schedule(event) {
      if (frame || (event?.target?.nodeType && menu.contains(event.target))) return;
      frame = win.requestAnimationFrame(() => { frame = 0; place(); });
    }
    const visible = new win.IntersectionObserver(([entry]) => {
      clipped = !entry.isIntersecting;
      schedule();
    });
    if (!pointer && trigger) visible.observe(trigger);
    const observer = new win.ResizeObserver(schedule);
    observer.observe(menu);
    if (trigger) observer.observe(trigger);
    win.addEventListener('resize', schedule, {signal});
    doc.addEventListener('scroll', schedule, {signal, capture:true, passive:true});
    viewport?.addEventListener('resize', schedule, {signal});
    viewport?.addEventListener('scroll', schedule, {signal});
    return {trigger, pointer, place, shortcut, dispose() {
      events.abort();
      observer.disconnect();
      visible.disconnect();
      win.cancelAnimationFrame(frame);
    }};
  }

  function positionOpenMenus() {
    const floating = webRail && positionRailMenu();
    const vw = doc.defaultView.innerWidth;
    const vh = doc.defaultView.innerHeight;
    for (const [menu, state] of menuAnchors) {
      if (!surface.contains(menu) || !(menu.matches('.w-ctx-popup[data-menu-for]') || menu.matches(messageMenu))) {
        state.dispose();
        menuAnchors.delete(menu);
      }
    }
    const open = new Set(surface.querySelectorAll(
      ':is(.w-msg, .w-docked-foot) .w-row > .w-menu-wrap.open > .w-popover-body[data-side="above"]'));
    for (const [popover, panel] of panels) {
      if (!open.has(popover)) {
        panel.dispose();
        panels.delete(popover);
      }
    }
    for (const popover of open) {
      const pane = popover.closest('.w-docked-content, .w-scroll, .w-docked, .w-nav-content') ?? surface;
      const row = popover.closest('.w-row');
      const panel = panels.get(popover);
      if (panel?.pane !== pane || panel.row !== row) {
        panel?.dispose();
        panels.set(popover, watchPanel(popover, pane, row));
      }
      panels.get(popover).place();
    }
    for (const menu of surface.querySelectorAll('.w-menu-popup[data-menu-for], .w-menu-wrap.open > .w-menu-popup')) {
      if (menu === floating) continue;
      const key = menu.dataset?.menuFor;
      const trigger = key
        ? (
          surface.querySelector(`[data-menu-toggle="${CSS.escape(key)}"]`)
          ?? surface.querySelector(`[data-ctx-menu="${CSS.escape(key)}"]`)
        )
        : menu.closest('.w-menu-wrap')?.querySelector('[data-a="menu_toggle"], [data-menu-toggle]');
      if ((key && menu.classList.contains('w-ctx-popup')) || (trigger && menu.matches(messageMenu))) {
        const pointer = key && ctxMenuAnchor?.key === key ? ctxMenuAnchor : null;
        const previous = menuAnchors.get(menu);
        if (!previous || previous.trigger !== trigger || previous.pointer !== pointer) {
          previous?.dispose();
          menuAnchors.set(menu, watchMenu(menu, trigger, pointer));
        }
        menuAnchors.get(menu).place();
        if (!previous && menuAnchors.get(menu).shortcut) {
          menu.querySelector('button:enabled')?.focus({preventScroll:true});
        }
      } else if (trigger) {
        const tr = trigger.getBoundingClientRect();
        const rect = menu.getBoundingClientRect();
        if (rect && rect.right > vw - 8) {
          menu.style.left = 'auto';
          menu.style.right = '0';
        }
        if (rect && rect.bottom > vh - 8 && tr.top > rect.height + 12) {
          menu.style.top = 'auto';
          menu.style.bottom = 'calc(100% + 4px)';
        }
      }
    }
  }

  // Follow the list that opts in. The scroller can also resize independently
  // of a render when a draft wraps, a keyboard opens or an image loads.
  const following = new Map();
  function followReplies() {
    const live = new Set();
    for (const list of surface.querySelectorAll('[data-follow-end="true"], [data-follow-end="1"]')) {
      const pane = list.closest('.w-docked-content, .w-scroll, .w-nav-content') ?? list;
      if (live.has(pane)) continue;
      live.add(pane);
      let state = following.get(pane);
      const last = list.lastElementChild;
      if (state?.list !== list) {
        state?.dispose();
        let frame;
        const history = pane.parentElement?.matches('.w-conversation') ? pane.parentElement : list.parentElement;
        const jump = history.querySelector(':scope > .w-history-jump');
        let opening, request, followEnd = false;
        const rail = history.querySelector(':scope > .w-prompts');
        let prompts, current, arrival;
        const toggle = jump?.querySelector('.w-prompt-toggle');
        const closePrompts = () => {
          if (!rail?.hasAttribute('data-open')) return;
          rail.removeAttribute('data-open');
          toggle.setAttribute('aria-expanded', 'false');
        };
        // Split views can hide the index while the reader moves through a
        // long thread. Bring its marker back when the margin returns, but
        // leave the list alone while someone is choosing a question.
        const centerPrompt = () => {
          if (!current || rail.children.length < 3 || rail.matches(':hover,:focus-within')) return;
          const room = rail.clientHeight;
          if (room && rail.scrollHeight > room) {
            rail.scrollTop = current.offsetTop - (room - current.offsetHeight) / 2;
          }
        };
        const locatePrompt = () => {
          if (!rail || prompts.length < 3) return;
          const buttons = rail.children;
          // The prompt at the reading line owns the reply below it. While
          // following a stream the last prompt stays current without layout reads.
          let low = 0, high = buttons.length;
          if (state.pinned) low = high;
          else {
            const {topOf} = viewport();
            while (low < high) {
              const mid = (low + high) >>> 1;
              if (topOf(prompts[mid]) <= 56) low = mid + 1;
              else high = mid;
            }
          }
          const button = buttons[Math.max(0, low - 1)];
          if (current === button) return;
          if (current) {
            current.removeAttribute('aria-current');
            current.tabIndex = -1;
          }
          current = button;
          current.setAttribute('aria-current', 'location');
          current.tabIndex = 0;
          centerPrompt();
        };
        let typed = '', lastKey = 0;
        const resetPrompt = event => {
          if (event.type === 'focusout') {
            event.target.removeAttribute('aria-description');
            if (!rail.contains(event.relatedTarget)) typed = '';
          }
          if (rail.contains(event.relatedTarget)) return;
          if (event.type === 'focusout' && event.relatedTarget !== toggle) closePrompts();
          rail.removeAttribute(event.type === 'focusout' ? 'data-touch' : 'data-dismissed');
          centerPrompt();
        };
        // Keep nearby context in motion, but never fly through screens
        // of unrelated messages or ask for pages between two destinations.
        const nearby = travel => motion.matches && travel >= 1 && travel <= pane.clientHeight * 1.5;
        const moveToTurn = (top, acrossPages = false) => {
          arrival?.cancel();
          const end = pane.scrollHeight - pane.clientHeight;
          const travel = Math.abs(Math.max(0, Math.min(top, end)) - pane.scrollTop);
          const smooth = !acrossPages && nearby(travel);
          pane.scrollTo({top, behavior:smooth ? 'smooth' : 'instant'});
          return smooth;
        };
        // Page through questions without moving the transcript. Compact
        // rows can wrap, so measure only the neighbours on this page.
        const pagePrompts = (lane, direction, from) => {
          const room = lane.clientHeight;
          const start = from.offsetTop;
          let target = from;
          for (;;) {
            const next = lane.children[Number(target.dataset.prompt) + direction];
            if (!next) break;
            const span = direction > 0 ? next.offsetTop + next.offsetHeight - start :
              start + from.offsetHeight - next.offsetTop;
            if (target !== from && span > room) break;
            target = next;
          }
          const top = target.offsetTop;
          const bottom = top + target.offsetHeight;
          const desired = lane.scrollTop + top - start;
          lane.scrollTop = Math.min(top, Math.max(bottom - room, desired));
          target.focus({preventScroll:true});
          return true;
        };
        // Type to explore the loaded questions without leaving the reply.
        // Keep Space and Enter for native button activation. Continue from
        // the focused match as the query grows, then wrap at the last turn.
        const typePrompt = event => {
          if (event.isComposing || event.defaultPrevented || event.ctrlKey || event.metaKey ||
              event.altKey || event.key === ' ' || [...event.key].length !== 1) {
            typed = '';
            return false;
          }
          event.preventDefault();
          const extend = typed && event.timeStamp - lastKey < 900;
          typed = extend ? typed + event.key : event.key;
          lastKey = event.timeStamp;
          const pattern = new RegExp(typed.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'iu');
          const buttons = rail.children;
          const start = Number(event.target.dataset.prompt) + (extend ? 0 : 1);
          for (let i = 0; i < buttons.length; i++) {
            const button = buttons[(start + i) % buttons.length];
            const text = promptText.get(button);
            const at = text.search(pattern);
            if (at < 0) continue;
            // Even a match beyond the abbreviated label should be visible.
            const word = text.lastIndexOf(' ', at - 1) + 1;
            const from = at - word < 12 ? word : at;
            button.ariaDescription = promptLabel((from ? '… ' : '') + text.slice(from, from + 161));
            button.focus({preventScroll:true});
            const top = button.offsetTop;
            const room = rail.clientHeight - button.offsetHeight;
            if (top < rail.scrollTop + 6 || top > rail.scrollTop + room - 6) {
              rail.scrollTop = top - room / 2;
            }
            break;
          }
          return true;
        };
        const readPrompt = event => {
          if (event.target.parentElement !== rail) return;
          if (event.type === 'keydown') {
            if (typePrompt(event)) return;
            event.target.removeAttribute('aria-description');
            if (event.key !== 'Escape') return navigateStrip(event, rail, 'button', true, false, pagePrompts);
            event.preventDefault();
          }
          if (rail.hasAttribute('data-open')) {
            closePrompts();
            if (event.type === 'keydown') {
              toggle.focus({preventScroll:true});
              return;
            }
          } else if (event.pointerType === 'touch' && !rail.hasAttribute('data-touch')) {
            // A first tap reveals the text. Selecting a line is a separate
            // gesture, so a touch user never has to guess from the marks.
            rail.setAttribute('data-touch', '');
            event.target.focus({preventScroll:true});
            return;
          }
          if (rail.matches(':hover')) rail.setAttribute('data-dismissed', '');
          pane.focus({preventScroll:true});
          if (event.type === 'keydown') return;
          const message = prompts[event.target.dataset.prompt];
          cancelJump();
          stopGlide();
          state.pinned = false;
          showJump();
          const distance = viewport().topOf(message) - 12;
          const glide = moveToTurn(pane.scrollTop + distance);
          const mark = 'inset 0 0 0 2px color-mix(in srgb, var(--tilo-focus, Highlight) 55%, transparent)';
          arrival = message.querySelector(':scope > .w-reading').animate(
            [{boxShadow:mark}, {boxShadow:mark, offset:0.4}, {boxShadow:'none'}],
            {duration:glide ? 1300 : 900, easing:motion.matches ? 'ease-in' : 'steps(1, end)'});
          if (!glide) track();
        };
        // Keep the localized jump action when the task itself is in sight.
        // Observe the actual caption so scrolling needs no extra layout reads.
        let caption, visibility;
        const refresh = () => {
          const live = jump && list.lastElementChild?.querySelector('[data-live-step]');
          if (caption !== live) {
            visibility?.disconnect();
            caption = live;
            jump?.removeAttribute('data-step-visible');
            if (caption) {
              visibility ??= new IntersectionObserver((entries, observer) => {
                const entry = entries.at(-1);
                if (entry.target === caption) jump.toggleAttribute('data-step-visible', entry.intersectionRatio >= observer.thresholds[0]);
              }, {root:pane, threshold:0.25});
              visibility.observe(caption);
            }
          }
          prompts = rail && updatePrompts(list, rail);
          if (toggle && (prompts.length < 3 || caption)) closePrompts();
          state.marker = list.querySelector(':scope > [data-unread]');
          const card = list.lastElementChild?.querySelector('[data-step-request]');
          if (card !== request) {
            request = card;
            followEnd = false;
            // Even a same-height replacement can introduce a new decision.
            if (state.pinned) pin();
          }
          state.earlier = Number(list.dataset.rowStart) > 0;
          state.later = Number(list.dataset.rowStart) + Number(list.dataset.rowCount) < Number(list.dataset.rowTotal);
          if (opening && !list.contains(opening)) opening = null;
          if (opening?.getAttribute('aria-expanded') === 'true') {
            const header = opening.parentElement;
            opening = null;
            const editor = header.parentElement.querySelector(':scope > .w-row + .w-col');
            if (editor) {
              // A short split can be smaller than the app's editor. Reveal
              // only the missing portion and keep its controls in reach.
              stopGlide();
              state.pinned = false;
              showJump();
              const {box:view, scale} = viewport();
              const room = (header.getBoundingClientRect().top - view.top) / scale - 8;
              const missing = (editor.getBoundingClientRect().bottom - view.bottom) / scale + 8;
              const distance = Math.min(room, missing);
              if (distance > 1) pane.scrollBy({top:distance, behavior:motion.matches ? 'smooth' : 'instant'});
              else track();
            }
          }
          showJump();
        };
        const showJump = () => {
          locatePrompt();
          if (jump) {
            // Keep the jump available until the entire divider can be read.
            // A partially clipped label can disappear inside the top fade.
            // At the end, measure without the shortcut's own row. Otherwise
            // closing the keyboard can leave the divider hidden solely by
            // its shortcut. Keep the row while scrolling or following a
            // growing reply until the bottom really fits without it.
            let above = false;
            if (state.marker && pane.scrollTop > 0) {
              const clipped = -viewport().topOf(state.marker);
              above = clipped > 0;
              if (above && state.pinned && jump.dataset.show && jump.parentElement === pane.parentElement) {
                const remaining = pane.scrollHeight - pane.clientHeight - pane.scrollTop;
                above = clipped + remaining > jump.offsetHeight;
              }
            }
            const beforePage = !state.marker && state.earlier && !state.later && list.hasAttribute('data-has-unread');
            // A reader can have unread messages above and new work below.
            // Offer both directions in the reserved row above the composer.
            const unread = above || beforePage;
            const both = unread && !state.pinned && jump.parentElement === pane.parentElement;
            const target = both ? 'unread latest' : unread ? 'unread' : state.pinned ? '' : 'latest';
            if (target !== 'latest') closePrompts();
            if (jump.dataset.show === target) return;
            const focused = jump.contains(doc.activeElement);
            jump.dataset.show = target;
            if (focused && !both) {
              const button = target && jump.querySelector('[data-jump="' + target + '"]');
              (button || pane).focus({preventScroll:true});
            }
          }
        };
        const track = () => {
          // A scroll event from pin() can arrive after another chunk has
          // grown the reply, before ResizeObserver sees the new height.
          // Only leave the end if the reader moved off the last pinned offset.
          // Font and viewport rounding can adjust a native scroll by one pixel.
          const atPin = state.pinned && Math.abs(pane.scrollTop - state.pinTop) <= 1;
          // The latest button gives its row back to the transcript at
          // the end. Count that space when a disclosure collapses too.
          const released = jump?.dataset.show === 'latest' && jump.parentElement === pane.parentElement
            ? jump.offsetHeight : 0;
          state.pinned = !state.later &&
            (atPin || pane.scrollHeight - pane.clientHeight - pane.scrollTop <= released + 2);
          if (!state.pinned) {
            stopGlide();
            if (pane.clientWidth === width) rememberLine();
          } else if (!atPin) {
            state.pinTop = pane.scrollTop;
            // Reaching the end by hand wins over framing this request.
            if (request) followEnd = true;
          }
          showJump();
          if (!frame && !state.pinned && (state.earlier || state.later)) {
            frame = doc.defaultView.requestAnimationFrame(() => {
              frame = null;
              if (!state.pinned) pageHistory(list, pane, sendWebCmd);
            });
          }
        };
        let activity, inspectedStep, resizedWhileOpening;
        const cancelJump = () => { opening = activity = inspectedStep = null; };
        const scrollKey = event => {
          if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '].includes(event.key)) cancelJump();
        };
        const go = event => {
          if (toggle && event.target.closest('.w-prompt-toggle') === toggle) {
            if (rail.hasAttribute('data-open')) closePrompts();
            else if (current) {
              rail.setAttribute('data-open', '');
              toggle.setAttribute('aria-expanded', 'true');
              current.focus({preventScroll:true});
              rail.scrollTop = current.offsetTop - (rail.clientHeight - current.offsetHeight) / 2;
            }
            return;
          }
          const action = event.target.closest('[data-jump]')?.dataset.jump;
          // Reveal the reason before the choices, even if a request is
          // taller than the pane. Never focus a decision button.
          if (action === 'review' && jump.dataset.show?.split(' ').includes('latest')) {
            const card = request;
            if (!card) return;
            cancelJump();
            card.focus({preventScroll:true});
            const distance = viewport().topOf(card) - 12;
            moveToTurn(pane.scrollTop + distance);
            return;
          }
          if (!action || !jump.dataset.show?.split(' ').includes(action)) return;
          cancelJump();
          if (action === 'latest') {
            selectedReply(pane)?.removeAllRanges();
            arrival?.cancel();
            if (state.later) {
              sendWebCmd({kind:'history', key:list.dataset.k, start:Number(list.dataset.rowTotal)});
              pane.scrollTop = pane.scrollHeight;
              track();
              return;
            }
            // Return directly across long threads. A nearby return uses
            // the streaming spring so each new line updates its destination.
            const end = pane.scrollHeight - pane.clientHeight;
            const glide = nearby(end - pane.scrollTop);
            followEnd = true;
            state.pinned = true;
            // Cancel any question navigation. An instant return may cross
            // the unread marker, so place its row before measuring again.
            pane.scrollTo({top:glide ? pane.scrollTop : end, behavior:'instant'});
            showJump();
            state.pinTop = pane.scrollTop;
            pin(glide);
            return;
          }
          if (action !== 'unread') return;
          stopGlide();
          const acrossPages = !state.marker;
          if (acrossPages) {
            sendWebCmd({kind:'history', key:list.dataset.k, target:'unread'});
            if (!list.isConnected || !state.marker) return;
          }
          const top = pane.scrollTop + viewport().topOf(state.marker) - 12;
          if (!moveToTurn(top, acrossPages)) {
            track();
            if (motion.matches) arrival = state.marker.animate(
              [{opacity:0.35, transform:'translateY(-4px)'}, {opacity:1, transform:'none'}],
              {duration:170, easing:'cubic-bezier(.2,.8,.2,1)'});
          }
        };
        // Let a long result keep its own collapse control below the
        // progress heading. Measure the actual wrapped titles once on
        // expansion or pane resize, never on scroll or streamed tokens.
        const stepSelector = '.w-msg[data-agent] > .w-col > .w-disclosure[open] .w-disclosure[open]';
        const placeSteps = () => {
          const insets = [];
          for (const step of list.querySelectorAll(stepSelector)) {
            const title = step.querySelector(':scope > summary:has(> .w-row-icon)');
            if (!title) continue;
            const run = step.parentElement.closest('.w-disclosure');
            const progress = run.querySelector(':scope > summary');
            const inset = progress?.offsetHeight ?? 0;
            const fits = inset && inset + title.offsetHeight <= pane.clientHeight / 3;
            insets.push([step, fits ? inset + 'px' : 'auto']);
          }
          for (const [step, inset] of insets) {
            step.style.setProperty('--step-inset', inset);
          }
        };
        const stepToggle = event => {
          if (event.target.matches('.w-disclosure[open]')) placeSteps();
        };
        // A turn near the composer may open almost entirely below the
        // fold. Reveal the first few steps, or the output of one step,
        // keeping the reply above them and any sticky title in view.
        const revealActivity = (header, resizing = false) => {
          const group = header.parentElement;
          if (!group?.open || !list.contains(group)) {
            activity = inspectedStep = null;
            return;
          }
          const body = group.querySelector(':scope > .w-disclosure-body');
          const {box:view, scale} = viewport();
          const box = header.getBoundingClientRect();
          const preview = Math.min(body?.getBoundingClientRect().height ?? 0, view.height * .45, 228 * scale);
          // The animated details box initially has no scroll range. Wait
          // until this portion exists, then issue a single native scroll.
          if (group.getBoundingClientRect().height + scale < box.height + preview) return;
          activity = null;
          const parent = group.parentElement.closest('.w-disclosure[open]')?.querySelector(':scope > summary');
          const top = parent && win.getComputedStyle(parent).position === 'sticky'
            ? Math.max(view.top, parent.getBoundingClientRect().bottom) : view.top;
          const distance = Math.min((box.top - top) / scale - 8, (box.bottom + preview - view.bottom) / scale + 8);
          if (distance > 1) pane.scrollBy({top:distance, behavior:!resizing && motion.matches ? 'smooth' : 'instant'});
        };
        // Opening history is a request to read here. Leave the heading
        // in place when there is already room to read the steps.
        const readHere = event => {
          opening = event.target.closest?.('[data-result-toggle][aria-expanded="false"]');
          const header = event.target.closest?.('.w-disclosure > summary');
          if (!header || event.target.closest('[data-stop-prop]')) return;
          activity = inspectedStep = null;
          const group = header.parentElement;
          if (!group.open) {
            group.style.removeProperty('--activity-skip');
            stopGlide();
            state.pinned = false;
            if (header.closest('.w-msg[data-agent]') && group.querySelector('summary > .w-row-icon')) {
              activity = header;
              resizedWhileOpening = false;
              if (header.querySelector(':scope > .w-row-icon')) inspectedStep = header;
            }
          } else if (win.getComputedStyle(header).position === 'sticky') {
            // Closing a long trace from its pinned heading should leave
            // this reply here, even if many more replies follow it.
            const {topOf} = viewport();
            const offset = topOf(group) - topOf(header);
            if (offset < -1) {
              // Offset the body by the same amount as the scroll so the
              // first frame still shows the steps under the pinned heading.
              if (motion.matches) group.style.setProperty('--activity-skip', offset + 'px');
              pane.scrollBy({top:offset, behavior:'instant'});
            }
          }
        };
        // Tabbing backwards can focus a step that the browser considers
        // visible even when a pinned (possibly wrapped) heading covers it.
        const revealStep = event => {
          if (activity && event.target !== activity) activity = null;
          if (inspectedStep && !inspectedStep.parentElement?.contains(event.target)) inspectedStep = null;
          const group = event.target.closest?.('.w-msg[data-agent] > .w-col > .w-disclosure[open]');
          const header = group?.querySelector(':scope > summary');
          if (!header || header.contains(event.target) || win.getComputedStyle(header).position !== 'sticky') return;
          const step = event.target.closest('.w-disclosure[open]')?.querySelector(':scope > summary');
          const pinned = step && step !== header && !step.contains(event.target) &&
            win.getComputedStyle(step).position === 'sticky' ? step : header;
          const edge = Math.max(header.getBoundingClientRect().bottom, pinned.getBoundingClientRect().bottom);
          const overlap = (edge - event.target.getBoundingClientRect().top) / viewport().scale + 4;
          if (overlap > 0) pane.scrollBy({top:-overlap, behavior:'instant'});
        };
        // The browser lays out streamed text one line at a time.
        // Follow a single incoming answer and its next lines as one motion.
        // A history load, reflow or keyboard resize still pins at once.
        const win = doc.defaultView;
        const motion = win.matchMedia('(prefers-reduced-motion: no-preference)');
        const {follow, stop:stopGlide, rememberLine, restoreLine, viewport} = replyMotion(pane, motion, track);
        let previousReply, width, height;
        const pin = (returning = false) => {
          const reply = list.lastElementChild;
          const w = pane.clientWidth, h = pane.clientHeight;
          // Only a change in scrollbar space affects the page inset.
          // Keep the same value across resizes and streamed replies.
          if (rail && list.hasAttribute('data-page-column')) {
            const gutter = (pane.offsetWidth - w) + 'px';
            if (history.style.getPropertyValue('--transcript-gutter') !== gutter) {
              history.style.setProperty('--transcript-gutter', gutter);
            }
          }
          if (toggle && rail.hasAttribute('data-open') && !toggle.offsetWidth) closePrompts();
          if (width !== w || height !== h) {
            centerPrompt();
            placeSteps();
          }
          // Passing the unread marker can reveal its navigation row in
          // the middle of a line advance. Include that space in the glide.
          const unreadAppeared = height > h && jump?.dataset.show === 'unread' && height - h === jump.offsetHeight;
          const stable = width === w && (height === h || unreadAppeared);
          const same = previousReply === reply && stable;
          const incoming = stable && appendedReply(list, previousReply, reply) &&
            reply.hasAttribute('data-agent');
          if (!state.pinned && w && width !== w && !activity) restoreLine();
          // A shorter pane (often the keyboard opening) can put the
          // selected step below the composer. Keep its output in view
          // without chasing the reader after a deliberate scroll.
          const narrowed = width !== w || height > h;
          previousReply = reply;
          width = w;
          height = h;
          if (activity) {
            showJump();
            // The disclosure may still be growing when the keyboard
            // resizes the pane. Remember the resize until the result fits
            // so we do not start a second glide as the keyboard settles.
            resizedWhileOpening ||= narrowed;
            revealActivity(activity, resizedWhileOpening);
            if (activity) return;
          } else if (inspectedStep && narrowed && !state.pinned && !selectedReply(pane)) {
            revealActivity(inspectedStep, true);
          }
          // Collapsing history can bring the end into view without a scroll.
          if (!state.pinned) return track();
          const from = pane.scrollTop;
          let to = pane.scrollHeight - h;
          // A short pane may only fit the buttons at the end of a decision.
          // Follow the reason instead, until the reader scrolls or it resolves.
          if (request && !followEnd) {
            const top = from + viewport().topOf(request);
            to = Math.min(to, Math.max(0, top - 12));
          }
          // The reader can scroll up after the frame's scroll events but
          // before this resize. Respect that movement even with motion off.
          // A shorter reply clamping the offset to its new end stays pinned.
          if ((same || incoming) && from < state.pinTop - 1 && to > from + 1) return track();
          const advance = incoming ? !request : same && reply?.matches('.w-msg[data-agent]');
          follow(state, to, returning || advance, returning);
        };
        const resize = new ResizeObserver(() => pin());
        state = {list, last, pinned: true, refresh, dispose() {
          activity = null;
          resize.disconnect();
          visibility?.disconnect();
          caption = null;
          arrival?.cancel();
          stopGlide();
          if (frame) doc.defaultView.cancelAnimationFrame(frame);
          jump?.removeEventListener('click', go);
          rail?.removeEventListener('click', readPrompt);
          rail?.removeEventListener('keydown', readPrompt);
          rail?.removeEventListener('pointerout', resetPrompt);
          rail?.removeEventListener('focusout', resetPrompt);
          pane.removeEventListener('scroll', track);
          pane.removeEventListener('keydown', scrollKey);
          pane.removeEventListener('wheel', cancelJump);
          pane.removeEventListener('pointerdown', cancelJump);
          list.removeEventListener('click', readHere, true);
          list.removeEventListener('toggle', stepToggle, true);
          list.removeEventListener('focusin', revealStep);
        }};
        following.set(pane, state);
        jump?.addEventListener('click', go);
        rail?.addEventListener('click', readPrompt);
        rail?.addEventListener('keydown', readPrompt);
        rail?.addEventListener('pointerout', resetPrompt);
        rail?.addEventListener('focusout', resetPrompt);
        pane.addEventListener('scroll', track, {passive: true});
        pane.addEventListener('keydown', scrollKey);
        pane.addEventListener('wheel', cancelJump, {passive:true});
        pane.addEventListener('pointerdown', cancelJump, {passive:true});
        list.addEventListener('click', readHere, true);
        list.addEventListener('toggle', stepToggle, true);
        list.addEventListener('focusin', revealStep);
        resize.observe(pane);
        if (pane !== list) resize.observe(list);
        if (toggle) resize.observe(toggle);
        request = list.lastElementChild?.querySelector('[data-step-request]');
        pin();
      } else {
        // Only animate a single appended message. A history load, a token in
        // the current reply or a reader browsing earlier turns stays still.
        if (state.pinned && appendedReply(list, state.last, last) &&
            doc.defaultView.matchMedia('(prefers-reduced-motion: no-preference)').matches) {
          // The moving transcript supplies the travel. Translating the last
          // reply too can extend the scroll range until the animation ends.
          const frames = last.hasAttribute('data-agent')
            ? [{opacity:0.45}, {opacity:1}]
            : [{opacity:0.45, transform:'translateY(5px)'}, {opacity:1, transform:'none'}];
          last.animate(frames, {duration:170, easing:'cubic-bezier(.2,.8,.2,1)'});
        }
        state.last = last;
      }
      state.refresh();
    }
    for (const [pane, state] of following) {
      if (live.has(pane)) continue;
      state.dispose();
      following.delete(pane);
    }
  }

  // Drag only an open drawer. Leave the browser's edge navigation alone.
  function drawerSwipe(shell, panel, backdrop, dismiss) {
    const controller = new AbortController();
    const on = (type, handler) => shell.addEventListener(type, handler, {signal:controller.signal});
    const trailing = panel.classList.contains('w-nav-inspector');
    const picker = panel.classList.contains('w-modal');
    const sheet = picker || (trailing && panel.dataset.placement === 'sheet');
    const capture = picker ? panel : shell;
    let drag, leaving;
    function pickerTitle() {
      const title = panel.querySelector(':scope > .w-modal-title');
      return title && getComputedStyle(title).getPropertyValue('--pull-sheet') ? title : null;
    }
    function refresh() {
      if (!drag?.extent) return;
      panel.style.transition = backdrop.style.transition = 'none';
      const offset = drag.sign * drag.progress * 100;
      panel.style.translate = sheet ? `0 ${offset}%` : `${offset}% 0`;
      // A dialog lives inside its scrim. Fade only its background.
      if (picker) backdrop.style.setProperty('--scrim-strength', `${100 - offset}%`);
      else backdrop.style.opacity = String(1 - drag.progress);
    }
    function reset() {
      if (drag?.extent) {
        panel.style.removeProperty('translate');
        backdrop.style.removeProperty(picker ? '--scrim-strength' : 'opacity');
        panel.style.removeProperty('transition');
        backdrop.style.removeProperty('transition');
      }
      drag = null;
    }
    on('pointerdown', e => {
      if (e.pointerType !== 'touch' || leaving) return;
      reset();
      if (picker && e.target !== pickerTitle()) return;
      if (!e.isPrimary || !(panel.contains(e.target) || e.target === backdrop) ||
          e.target.closest('input,textarea,select,[contenteditable],[role="slider"],[draggable="true"]')) return;
      // A preview can scroll in both directions. Only its handle and
      // backdrop dismiss it, leaving tables and text alone.
      if (trailing && e.target !== backdrop && !e.target.closest('.w-inspector-handle')) return;
      drag = {id:e.pointerId, x:e.clientX, y:e.clientY, time:e.timeStamp,
        sign:sheet || panel.matches(':dir(rtl)') !== trailing ? 1 : -1};
    });
    on('pointermove', e => {
      if (drag?.id !== e.pointerId) return;
      const travel = (sheet ? e.clientY - drag.y : e.clientX - drag.x) * drag.sign;
      if (!drag.extent) {
        const across = Math.abs(sheet ? e.clientX - drag.x : e.clientY - drag.y);
        if (Math.max(Math.abs(travel), across) < 8) return;
        if (travel <= across) return reset();
        // Keep release off rows and the click-to-dismiss backdrop.
        capture.setPointerCapture(e.pointerId);
        const rect = panel.getBoundingClientRect();
        const bounds = shell.getBoundingClientRect();
        drag.extent = sheet ? rect.height : rect.width;
        drag.start = sheet ? rect.bottom - bounds.bottom : drag.sign > 0 ? rect.right - bounds.right : bounds.left - rect.left;
      }
      drag.distance = travel;
      drag.progress = Math.max(0, Math.min(1, (drag.start + travel) / drag.extent));
      refresh();
    });
    on('pointerup', e => {
      if (drag?.id !== e.pointerId) return;
      const flick = drag.distance > 40 && drag.distance > (e.timeStamp - drag.time) * 0.65;
      const close = drag.progress >= 0.4 || flick;
      reset();
      if (!close) return;
      if (!picker) return dismiss();
      // Finish the pull using the same motion as entry. A replacement
      // step or a resize must never dismiss the next dialog.
      const title = pickerTitle();
      if (!title) return;
      panel.style.translate = '0 100%';
      backdrop.style.setProperty('--scrim-strength', '0%');
      leaving = panel.getAnimations().find(a => a.transitionProperty === 'translate');
      const finish = accepted => {
        leaving = null;
        panel.style.removeProperty('translate');
        backdrop.style.removeProperty('--scrim-strength');
        if (accepted && !controller.signal.aborted && title === pickerTitle()) dismiss();
      };
      if (leaving) leaving.finished.then(() => finish(true), () => finish(false));
      else finish(true);
    });
    on('pointercancel', e => { if (drag?.id === e.pointerId) reset(); });
    on('lostpointercapture', e => {
      if (e.target === capture && drag?.id === e.pointerId) reset();
    });
    return {refresh, dispose() { controller.abort(); leaving?.cancel(); reset(); }};
  }

  let drawer = null;
  const drawerQuery = ':scope > .w-nav-columns > .w-nav-sidebar';
  const focusable = 'button:enabled, summary, [href], input:enabled, select:enabled, textarea:enabled, [tabindex]:not([tabindex="-1"])';
  // Keep modality local to this app. The shell still owns its rail and launcher.
  // WebWindow paints the app, then a form, then a confirmation, in that order.
  let modal = null, pickerSwipe = null;
  const origins = new WeakMap();
  const stepChoices = new WeakMap();
  const fieldOrigins = new WeakMap();
  const blocked = [];
  // A dismissible utility panel in a layer over another view owns
  // that layer until dismissed. Inline panels and banners stay in flow.
  function preparePanelLayers(root) {
    for (const panel of root.querySelectorAll('.w-layer > .w-row:not([data-at]):nth-child(n+2 of :not([hidden])) > .w-panel[data-panel-dismiss]:only-child')) {
      const host = panel.parentElement;
      host.dataset.panelLayer = host.style.alignItems === 'flex-end' ? 'bottom' : 'top';
      panel.setAttribute('role', 'dialog');
      panel.setAttribute('aria-modal', 'true');
      panel.tabIndex = -1;
    }
  }

  function visibleModal() {
    const visible = selector => [...surface.querySelectorAll(selector)].findLast(panel => panel.getClientRects().length);
    return visible('.w-modal-backdrop > .w-modal') ?? visible('[data-panel-layer] > .w-panel') ?? null;
  }

  function modalStops() {
    // A shortcut guide can become scrollable while the pane resizes
    // without a new app render. Include it only while it needs paging.
    const guide = modal.querySelector(':scope > .w-modal-body:has(.w-key-hints)');
    if (guide) guide.tabIndex = guide.scrollHeight > guide.clientHeight ? 0 : -1;
    return [...modal.querySelectorAll(focusable + ', [contenteditable="true"]')].filter(el =>
      !el.matches(':disabled') && !el.closest('[inert]') && el.getClientRects().length &&
      (el.tabIndex >= 0 || (el.isContentEditable && !el.hasAttribute('tabindex'))) &&
      doc.defaultView.getComputedStyle(el).visibility === 'visible');
  }

  // A keyed button can be reused for a different action while its dialog is open.
  function openerKey(el) {
    const {record, field, ev, a, val, cmd} = el.dataset;
    return JSON.stringify([controlKey(el), record, field, ev, a, val, cmd, el.getAttribute('href')]);
  }

  function beforeModalPaint(active, gesture) {
    const previous = modal;
    const pickerStep = previous?.querySelector('.w-swapped')?.dataset.swap;
    const owned = previous?.contains(active) || previous?.contains(gesture);
    // WebKit can leave focus on the body when a button is clicked.
    const trigger = gesture ?? active;
    const opener = surface.contains(trigger)
      ? {trigger, key:openerKey(trigger)} : null;
    // A choice can open another step inside the same dialog. Its row
    // disappears during reconciliation, so keep only the action identity.
    const steps = previous?.contains(trigger) ? trigger.closest('.w-swapped[data-swap]') : null;
    const step = steps?.dataset.swap;
    const choice = steps && trigger.closest('.w-list-row[role="button"][data-k]');
    const choiceKey = choice && steps.contains(choice) && openerKey(choice);
    // Release only our own attributes before the renderer reconciles the next ones.
    for (const node of blocked) node.inert = false;
    blocked.length = 0;
    return () => {
      modal = visibleModal();
      if (previous !== modal || pickerStep !== modal?.querySelector('.w-swapped')?.dataset.swap) {
        pickerSwipe?.dispose();
        pickerSwipe = null;
        if (modal?.matches('.w-modal:has(.w-swapped)')) {
          const backdrop = modal.parentElement;
          pickerSwipe = drawerSwipe(backdrop, modal, backdrop, () => dismissModalBackdrop(backdrop));
        }
      } else pickerSwipe?.refresh();
      if (modal) {
        if (!origins.has(modal) && opener && !modal.contains(trigger)) origins.set(modal, opener);
        for (let child = modal.parentElement; child !== surface; child = child.parentElement) {
          for (const node of child.parentElement.children) {
            if (node === child || node.inert || node.matches('.w-notices')) continue;
            node.inert = true;
            blocked.push(node);
          }
        }
      }
      if (!doc.hasFocus() || surface.closest('[inert]') ||
          (doc.activeElement !== doc.body && !surface.contains(doc.activeElement))) return;
      if (previous && previous !== modal && owned) {
        const origin = origins.get(previous);
        if (origin && (modal ?? surface).contains(origin.trigger) &&
            openerKey(origin.trigger) === origin.key) {
          // A command in a collapsed toolbar menu is no longer focusable.
          const summary = origin.trigger.closest('details.w-overflow-menu:not([open])')
            ?.querySelector(':scope > summary');
          (summary ?? origin.trigger).focus({preventScroll:true});
        }
      }
      if (!modal) return;
      const changedStep = steps && previous === modal && modal.contains(steps) && steps.dataset.swap !== step;
      if (modal.contains(doc.activeElement) && !(changedStep && gesture)) return;
      const stops = modalStops();
      if (changedStep) {
        const prior = stepChoices.get(steps);
        if (prior?.step === steps.dataset.swap) {
          stepChoices.delete(steps);
          const row = stops.find(el => steps.contains(el) && openerKey(el) === prior.key);
          if (row) {
            row.focus({preventScroll:true});
            row.scrollIntoView({block:'center', inline:'nearest', behavior:'instant', container:'nearest'});
            return;
          }
        }
        if (choiceKey) stepChoices.set(steps, {step, key:choiceKey});
        // A tall outgoing step may have been scrolled to its final action.
        const body = steps.closest('.w-modal-body');
        if (body) body.scrollTop = 0;
      }
      // A utility panel's first action can clear notifications or open
      // another page. Enter must not run it on arrival.
      const title = modal.hasAttribute('data-panel-dismiss') ? modal :
        modal.querySelector('.w-swapped, :scope > .w-modal-body[tabindex="-1"] .w-key-hints') &&
          modal.querySelector('.w-modal-title');
      if (title) title.tabIndex = -1;
      const cancel = stops.find(el => el.matches('.w-modal-actions > button.secondary'));
      const first = stops.find(el => el.hasAttribute('autofocus')) ?? title ??
        (modal.querySelector('.w-modal-actions > .destructive') ? cancel : stops[0]);
      if (!first) modal.tabIndex = -1;
      (first ?? modal).focus({preventScroll:true});
    };
  }

  function modalTab(ev) {
    const stops = modalStops();
    const edge = ev.shiftKey ? stops[0] : stops.at(-1);
    if (stops.includes(doc.activeElement) && doc.activeElement !== edge) return false;
    ev.preventDefault();
    const next = ev.shiftKey ? stops.at(-1) : stops[0];
    if (!next) modal.tabIndex = -1;
    (next ?? modal).focus();
    return true;
  }

  function treeDocument(panel) {
    const [row, other] = panel.querySelectorAll('.w-tree-node[aria-selected=true][data-resource]:not([hidden])');
    if (!row || other || !row.getClientRects().length) return;
    const page = panel.parentElement.querySelector(':scope > .w-nav-main > .w-nav-content > .w-scroll.fill');
    const address = toPublishedResourceAddress(resolvedAppId, row.dataset.resource);
    // The page can also have a discussion with its own draft binding.
    const [body, otherBody] = page?.querySelectorAll(noteEditor) ?? [];
    if (address && body && !otherBody && toPublishedResourceAddress(resolvedAppId, body.dataset.record) === address) {
      return {row, page, address};
    }
  }

  // The tree and the document have separate scroll positions. A command
  // in the open drawer can change both without clicking a destination.
  function beforeTreeChoice(gesture) {
    const opened = drawer, active = doc.activeElement;
    const panel = opened.shell.querySelector(drawerQuery);
    if (!gesture.matches?.('[role=menuitem], [role=menuitemcheckbox]') || !panel?.contains(gesture) || !opened.current() || !doc.hasFocus() ||
        (active !== doc.body && !gesture.contains(active))) return;
    const before = treeDocument(panel);
    if (!before) return;
    return () => {
      if (drawer !== opened || !opened.current() || !doc.hasFocus() || modal ||
          !opened.shell.contains(panel) || (doc.activeElement !== doc.body && doc.activeElement !== active)) return;
      const next = treeDocument(panel);
      if (!next || next.address === before.address) return;
      // A new item opens at the start, independent of the previous item's scroll.
      next.page.scrollTop = 0;
      revealOverviewRow(next.row);
      // Only take over from a menu item the command itself removed.
      if (active !== doc.body && !gesture.isConnected && doc.activeElement === doc.body) {
        next.row.focus({preventScroll:true});
      }
    };
  }

  function closeDrawer(restore = true) {
    if (!drawer) return;
    const {shell, trigger, observer, swipe, current, key} = drawer;
    drawer = null;
    observer.disconnect();
    swipe?.dispose();
    shell.removeAttribute('data-drawer-open');
    if (trigger.matches('.w-inspector-toggle')) trigger.setAttribute('aria-expanded', 'false');
    else trigger.removeAttribute('aria-expanded');
    if (restore && current() && surface.contains(trigger) && doc.hasFocus() && openerKey(trigger) === key) {
      trigger.focus({preventScroll:true});
    }
  }
  // Honour a view's open request once. A reply or a background refresh
  // must not lift the sheet again after the person has dismissed it.
  let requestedPanels = new Set();
  function syncInspectors(requested) {
    if (!requested && !requestedPanels.size) return;
    const panels = new Set(requested ? surface.querySelectorAll('[data-inspector-requested]') : []);
    for (const panel of panels) {
      if (requestedPanels.has(panel) || drawer || modal) continue;
      const shell = panel.closest('.w-nav-shell');
      const toggle = shell?.querySelector(':scope > .w-nav-columns > .w-nav-main > .w-nav-head > .w-inspector-toggle');
      if (toggle?.offsetWidth) openDrawer(shell, toggle);
    }
    requestedPanels = panels;
  }

  function openDrawer(shell, trigger) {
    if (!shell) return;
    closeDrawer(false);
    const inspector = trigger.matches('.w-inspector-toggle');
    const query = inspector ? ':scope > .w-nav-columns > .w-nav-inspector' : drawerQuery;
    const panel = shell.querySelector(query);
    shell.dataset.drawerOpen = inspector ? 'inspector' : 'true';
    trigger.setAttribute('aria-expanded', 'true');
    // The sidebar and inspector can dock at different widths. Follow
    // the rendered placement even if a pane comes and goes without a resize.
    const observer = new ResizeObserver(() => {
      if (drawer?.shell === shell && shell.clientWidth > 768 &&
          (!panel || doc.defaultView.getComputedStyle(panel).position !== 'absolute')) {
        closeDrawer(false);
      }
    });
    drawer = {shell, trigger, observer, query, current:viewportOwner(), key:openerKey(trigger)};
    observer.observe(shell);
    if (!panel) return;
    observer.observe(panel);
    const backdrop = shell.querySelector(':scope > .w-drawer-backdrop');
    if (backdrop) drawer.swipe = drawerSwipe(shell, panel, backdrop, closeDrawer);
    const tree = drawer.current() && treeDocument(panel);
    const selected = tree?.row ?? panel.querySelector('.w-nav-item[aria-current], .w-nav-item.selected');
    const first = [...panel.querySelectorAll(focusable)].find(el => el.getClientRects().length);
    const item = selected?.getClientRects().length ? selected : first;
    if (!item) panel.tabIndex = -1;
    (item ?? panel).focus({preventScroll:true});
    if (tree) revealOverviewRow(tree.row);
    else if (!inspector) item?.scrollIntoView({block:'nearest', inline:'nearest'});
  }

  const isBrowser = () => resolvedAppId === 'so.tilo.browser' || appDir === 'apps/tl/browser';
  const addressField = () => windowBar && isBrowser() &&
    surface.querySelector('input.w-input[data-record][data-k][data-submit="1"]:not(:disabled)');
  const frameAddress = () => surface.querySelector('.w-webview > iframe.w-webview-frame[sandbox]')?.getAttribute('src');
  // Only a local edit of this field can supply a missing scheme. Rebinding
  // a record or filling the control from a patch cannot grant that intent.
  const addressEdits = new WeakMap();
  function currentAddressEdit(field, edit) {
    return edit && field === addressField() && windowBar.selected() &&
      edit.owner === windowBar.draftOwner() && edit.session === client.peer.actions &&
      field.value === edit.value && field.dataset.record === edit.record &&
      field.dataset.k === edit.k && field.dataset.lvl === edit.lvl;
  }
  let addressNotice, invalidAddress;
  function clearAddressNotice() {
    invalidAddress?.removeAttribute('aria-invalid');
    invalidAddress = null;
    addressNotice?.close?.();
    addressNotice = null;
  }

  // Back, Forward and opening a remembered site are explicit activations
  // in the desktop bar. They go through the mounted address control and
  // the same synchronous frame check as Enter. Never replay a patch.
  function submitAddress(event, value, previous) {
    const field = addressField();
    if (!event?.isTrusted || event.type !== 'click' || disposed || !field?.getClientRects().length ||
        !client.peer?.resourceScope || (frameAddress() || '') !== (previous || '')) return;
    editAndSubmitAddress(field, value);
  }

  function editAndSubmitAddress(field, value) {
    const {record, k, lvl, a} = field.dataset;
    if (!record || !k || a !== 'edit' || field.readOnly || !windowBar.selected()) return;
    clearAddressNotice();
    addressEdits.delete(field);
    field.focus({preventScroll:true});
    if (doc.activeElement !== field) return;
    field.value = value;
    const edit = sendWebCmd({kind:'edit', level:lvl || 'root', key:k, text:value, mode:a});
    if (!edit?.ok || !windowBar.selected() || field !== addressField() || doc.activeElement !== field ||
        field.value !== value || field.dataset.record !== record || field.dataset.k !== k ||
        field.dataset.lvl !== lvl || field.dataset.a !== a || field.readOnly) return;
    sendWebCmd({kind:'fire', level:lvl || 'root', key:k, event:'submit', value}, {submitted:value});
  }

  // Outlines arrive in display order. Keep disclosure local to this pane
  // and keyed by resource, including folds nested inside a closed branch.
  const folds = new WeakMap();
  // Nav branches are nested DOM groups. Use the stable destination,
  // not the row index, as live jobs can move or finish between patches.
  function navBranch(toggle, flip = false) {
    const row = toggle.parentElement;
    const item = row.querySelector('.w-nav-item[data-nav-key]');
    const tree = row.closest('.w-nav-section, .w-nav-list, .w-nav-sidebar') || surface;
    const key = item?.dataset.navKey;
    if (!key) return;
    const closed = folds.get(tree);
    if (flip) {
      if (closed) {
        if (!closed.delete(key)) closed.add(key);
      } else folds.set(tree, new Set([key]));
    }
    toggle.setAttribute('aria-expanded', String(!folds.get(tree)?.has(key)));
    const title = item.querySelector('.w-nav-item-label')?.textContent;
    if (title) toggle.setAttribute('aria-label', title);
  }
  function outlineRows(tree, start, visibleOnly = false) {
    const rows = doc.createTreeWalker(tree, NodeFilter.SHOW_ELEMENT, el =>
      el.parentElement === tree && el.matches('.w-tree-node') && !(visibleOnly && el.hidden)
        ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT);
    if (start) rows.currentNode = start;
    return rows;
  }
  // Live patches restore the entire outline. A local fold only touches
  // descendants up to the next sibling, retaining their own fold choices.
  const reveals = new WeakMap();
  function showBranches(tree, closed, branch = null) {
    const level = Number(branch?.dataset.depth || 0);
    const duration = branch?.getAttribute('aria-expanded') === 'false' &&
      doc.defaultView.matchMedia('(prefers-reduced-motion: no-preference)').matches
      ? fadeDuration(tree) : 0;
    let hiddenBelow = Infinity;
    let animated = 0;
    const rows = outlineRows(tree, branch);
    for (let row = branch ?? rows.nextNode(); row; row = rows.nextNode()) {
      const depth = Number(row.dataset.depth || 0);
      if (branch && row !== branch && depth <= level) break;
      const hidden = depth > hiddenBelow;
      if (row.hidden !== hidden) {
        reveals.get(row)?.cancel();
        row.hidden = hidden;
        // Bound work even for folders containing thousands of entries.
        if (!hidden && duration > 0 && animated < 12) {
          const reveal = row.animate([
            {opacity:0, translate:'0 -4px'}, {opacity:1, translate:'0 0'},
          ], {duration, easing:'ease-out'});
          reveals.set(row, reveal);
          reveal.onfinish = reveal.oncancel = () => {
            if (reveals.get(row) === reveal) reveals.delete(row);
          };
          animated++;
        }
      }
      if (!hidden) hiddenBelow = Infinity;
      if (!row.hasAttribute('aria-expanded')) continue;
      const folded = closed.has(row.dataset.resource || row.dataset.k);
      const expanded = String(!folded);
      if (row.getAttribute('aria-expanded') !== expanded) row.setAttribute('aria-expanded', expanded);
      if (folded && !hidden) hiddenBelow = depth;
    }
  }
  function toggleBranch(row) {
    const tree = row.parentElement;
    const closed = folds.get(tree) ?? new Set();
    const id = row.dataset.resource || row.dataset.k;
    if (!closed.delete(id)) closed.add(id);
    if (closed.size) folds.set(tree, closed);
    else folds.delete(tree);
    showBranches(tree, closed, row);
    row.focus({preventScroll:true});
  }
  function treeKey(ev) {
    const row = ev.target;
    if (!row.matches?.('.w-tree-node') || ev.altKey || ev.ctrlKey || ev.metaKey) return;
    if (!['ArrowUp','ArrowDown','ArrowLeft','ArrowRight','Enter',' '].includes(ev.key)) return;
    ev.preventDefault();
    if (ev.key === 'Enter' || ev.key === ' ') {
      const check = ev.key === ' ' && row.querySelector(':scope > .w-row-check');
      if (!ev.repeat) (check || row).click();
      return;
    }
    const expanded = row.getAttribute('aria-expanded');
    if ((ev.key === 'ArrowLeft' && expanded === 'true') ||
        (ev.key === 'ArrowRight' && expanded === 'false')) {
      toggleBranch(row);
      return;
    }
    const rows = outlineRows(row.parentElement, row, true);
    if (ev.key === 'ArrowLeft') {
      for (let parent = rows.previousNode(); parent; parent = rows.previousNode()) {
        if (Number(parent.ariaLevel) < Number(row.ariaLevel)) {
          parent.focus();
          break;
        }
      }
    } else if (ev.key !== 'ArrowRight' || expanded === 'true') {
      (ev.key === 'ArrowUp' ? rows.previousNode() : rows.nextNode())?.focus();
    }
  }

  function applyWebBody(html, {staleDate = false, reconcileDate = false, preserveInputValue = false, submitted = null, gesture = null, force = false, cancelledAddress = null} = {}) {
    if (typeof html !== 'string') return;
    if (dateEdit && !liveDate(dateEdit)) {
      const {el} = dateEdit;
      dateEdit = null;
      if (el.matches(dateField)) el.value = el._tiloAppVal ?? el.defaultValue;
      el.blur();
      lastRenderedHtml = '';
    }
    retirePreviousNoteEditor();
    if (client?.peer && html.includes('data-field')) noteOwner ??= editorOwner();
    historyFeed?.refresh();
    activity?.refresh();
    if (!force && !submitted && !cancelledAddress && html === lastRenderedHtml && surface.childNodes.length > 0) {
      // A pane first painted while hidden can become visible with the same markup.
      if (!modal && (html.includes('w-modal-backdrop') || html.includes('data-panel-dismiss'))) beforeModalPaint(doc.activeElement, gesture)();
      positionOpenMenus();
      reportDocument();
      return;
    }
    runs?.reset();
    boards?.reset();
    swipes?.reset();
    const features = new Set(html.match(pageMarkers));
    if (features.has('w-toolbar-spacer')) features.add('w-toolbar');
    const reorder = features.has('data-reorder');
    const wasEmpty = surface.childNodes.length === 0;
    // A streaming update or a keystroke stays on the layout-free path.
    const opening = features.has('data-centre') && !features.has('data-follow-end') &&
      lastRenderedHtml.includes('data-follow-end');
    const sending = features.has('data-follow-end') && !lastRenderedHtml.includes('data-follow-end') &&
      lastRenderedHtml.includes('w-empty inline');
    const movingDraft = (opening || sending) && doc.defaultView.matchMedia('(prefers-reduced-motion: no-preference)').matches &&
      surface.querySelector(opening
        ? ':is(.w-conversation, .w-docked-content):has([data-follow-end]) + .w-docked-foot:has(textarea.w-rich-input)'
        : '.w-docked-content:has(.w-empty.inline) + .w-docked-foot');
    const start = movingDraft ? departingDraft(movingDraft) : null;
    lastRenderedHtml = html;
    const active = doc.activeElement;
    // Inline editors replace their opener. Keep its action identity in the
    // local container only, so two panels can edit the same record.
    const region = gesture?.closest?.('.w-msg, .w-swapped, .w-card-body');
    const origin = region && gesture.matches('button[data-k]') && openerKey(gesture);
    const finishTree = drawer && gesture && beforeTreeChoice(gesture);
    const finishModal = modal || features.has('w-modal-backdrop') || features.has('data-panel-dismiss')
      ? beforeModalPaint(active, gesture) : null;
    if (!flights && (features.has('data-flight-to') || features.has('data-landing') || features.has('w-magnify'))) {
      flights = windowFlights(surface, sendWebCmd);
    }
    const template = wasEmpty && !isBrowser() ? null : doc.createElement('template');
    (template ?? surface).innerHTML = html;
    const incoming = template?.content ?? surface;
    if (features.has('data-panel-dismiss')) preparePanelLayers(incoming);
    if (features.has('w-block-editor')) prepareProse(incoming);
    if (isBrowser()) prepareBrowserPage(surface, incoming, submitted, windowBar?.ownsPage);
    if (reorder) prepareRuns(incoming);
    if (features.has('w-magnify')) prepareDockEdges(incoming);
    if (features.has('w-nav-head') || features.has('w-view-tabs') || features.has('w-toolbar')) {
      composePageHeaders(incoming);
    }
    if (features.has('w-seg-group')) prepareSegments(incoming);
    if (features.has('data-opens-item')) composeOverview(incoming);
    if (features.has('w-history-jump')) composeHistory(incoming, resolvedAppId === 'so.tilo.assistant');
    if (resolvedAppId === 'so.tilo.calendar' && features.has('w-timeline-month')) prepareMonth(incoming);
    if (template) {
      if (resolvedAppId === 'so.tilo.notes' && !noteDraft && active?.matches?.(noteEditor)
          && surface.contains(active)) {
        const next = incoming.querySelector(noteEditor);
        if (next && !next.hidden && next.dataset.record === active.dataset.record && next.dataset.field === active.dataset.field
            && next.dataset.k === active.dataset.k) refreshParagraphs(active, next.value);
      }
      panelDrag?.before(incoming);
      flights?.before(incoming, runs?.dropping);
      // Removing a focused field can itself fire focusout while the engine
      // already addresses a different record. Never submit during that swap.
      const editing = dateEdit;
      // Keep native segment selection while still painting unrelated incoming changes.
      const protectDate = editing && (editing.pending || staleDate) && liveDate(editing);
      const nativeDate = protectDate && editing.el.value;
      dateEdit = null;
      // Only a cancelled address accepts its value from this response while
      // focused. Blurring first would lose the keyboard position on Escape.
      morphChildren(surface, incoming, active === cancelledAddress ? null : active, preserveInputValue);
      if (editing && surface.contains(editing.el)) {
        const {el} = editing;
        const saved = el._tiloAppVal ?? el.defaultValue;
        if (liveDate(editing) && doc.activeElement === el && (protectDate || saved === editing.before)) {
          if (protectDate && el.value !== nativeDate) el.value = nativeDate;
          dateEdit = editing;
        } else if (reconcileDate && liveDate(editing) && doc.activeElement === el && !editing.typing) {
          el.value = editing.before = saved;
          dateEdit = editing;
        } else {
          el.value = saved;
          el.blur();
        }
      }
      if (guardingEdits) updateLeaveWarning();
      if (windowBar && isBrowser()) windowBar.onAddress(frameAddress(), submitted);
      if (noteDraft) {
        const {control, record, field, text} = noteDraft;
        if (surface.contains(control) && control.dataset.record === record
            && control.dataset.field === field && sameSession(noteDraft)) {
          if (control.value !== text) control.value = text;
        } else noteDraft = null;
      }
    }
    if (features.has('data-dialogue') || features.has('w-rich-input')) actionHints ??= conversationHints(surface);
    actionHints?.refresh();
    if (features.has('data-dialogue')) {
      for (const row of surface.querySelectorAll(messageActions)) {
        row.setAttribute('role', 'toolbar');
        // Short prose can share the byline with its tools. Keep long
        // replies, code and attached views actionable at their last line.
        // Use the document here to avoid a synchronous layout per reply.
        if (row.matches('.w-row') && row.parentElement.hasAttribute('data-agent')) {
          const [head, body, after, tools] = row.parentElement.children;
          const plain = after === row || (tools === row && after.matches('.w-row:has(> .role-caption.truncate)'));
          row.toggleAttribute('data-brief', plain && head.matches('.w-msg-head') && body.matches('.w-reading') &&
            body.childElementCount <= 3 && !body.querySelector('pre, table, img, li, br') &&
            body.textContent.length <= 240);
        } else if (row.matches('.w-hover-toolbar')) {
          // Leave long prompts and rich content the full reading width.
          const body = row.parentElement.querySelector(':scope > .w-reading');
          row.toggleAttribute('data-brief', row.parentElement.matches('[data-mine="1"]:not([data-agent])') &&
            body?.childElementCount === 1 &&
            body.firstElementChild.matches('p') && !body.querySelector('br, img, code') &&
            body.textContent.length <= 160);
        }
        messageStop(row);
      }
    }
    if (features.has('w-autocomplete')) syncCompletions(surface);
    switches.paint();
    if (features.has('data-tree-toggle')) {
      for (const toggle of surface.querySelectorAll('[data-tree-toggle]')) navBranch(toggle);
    }
    if (features.has('w-tree-node')) {
      for (const tree of surface.querySelectorAll('.w-tree')) {
        const closed = folds.get(tree);
        if (closed) showBranches(tree, closed);
      }
    }
    // HTML has no mixed attribute. Set the native property too, so a
    // forced-colors checkbox and its keyboard action reflect the same state.
    if (features.has('aria-checked="mixed"')) {
      for (const input of surface.querySelectorAll('.w-checkbox > input[aria-checked="mixed"]')) {
        input.indeterminate = true;
      }
    }
    if (!tools && features.has('w-toolbar') && surface.querySelector('.w-tool-page')) {
      tools = documentTools(surface, () => !disposed && pressVisible(host, surface, windowBar) &&
        !client?.peer?.actions?.retired?.aborted);
    }
    copies.reconcile();
    tools?.refresh();
    if (features.has('w-table-wrap')) {
      tables ??= readingTables(surface);
      tables.refresh();
    } else tables?.disconnect();
    paths?.disconnect();
    if (features.has('w-path-lines')) {
      paths ??= pathLines(surface);
      for (const label of surface.querySelectorAll('.w-path-lines')) paths.observe(label);
    }
    if (features.has('w-window-frame')) {
      for (const lane of surface.querySelectorAll('.w-scroll.across.fill')) {
        revealSelection(lane, lane.querySelector(':scope > .w-row > .w-row-item > .w-drop-target > .w-window-frame.focused'));
      }
    }
    if (features.has('data-select-value')) {
      for (const list of surface.querySelectorAll('.w-vlist[data-select-value]')) {
        // Reconciliation can reuse a row for a different file.
        const value = list.dataset.revealValue;
        if (value === revealedItems.get(list)) continue;
        const row = value && list.querySelector(`:scope > [data-list-value="${CSS.escape(value)}"][aria-current]`);
        revealSelection(list, row, value);
      }
    }
    if (features.has('w-tab-strip')) {
      for (const strip of surface.querySelectorAll('.w-tab-strip')) {
        revealSelection(strip, strip.querySelector(':scope > .w-tab.active'));
      }
    }
    if (!dock && features.has('w-magnify')) dock = dockMotion(surface, flights.followDock);
    dock?.refresh(features.has('data-flight-to'));
    if (features.has('data-swipe')) swipes ??= rowSwipes(surface, sendWebCmd);
    if (features.has('w-board')) {
      boards ??= boardGestures(surface, sendWebCmd);
    } else if (boards) {
      boards.dispose();
      boards = null;
    }
    if (reorder) {
      runs ??= runGestures(surface,sendWebCmd,() => dock?.rest());
    } else if (runs) {
      runs.dispose();
      runs = null;
    }
    if (!canvases && features.has('w-map canvas')) canvases = canvasMotion(surface, sendWebCmd);
    canvases?.refresh();
    emojiPicker?.refresh();
    flights?.refresh();
    if (windowSource && resolvedAppId === 'so.tilo.shell' && features.has('data-window-picture')) {
      pictures ??= windowPictures(surface, pictureSource);
    }
    pictures?.refresh();
    if (!drawings && features.has('w-drawing')) drawings = drawingGestures(surface, sendWebCmd, grip => dock?.resizeGrip(grip));
    drawings?.refresh();
    if (!panelDrag && features.has('data-positioned')) {
      panelDrag = panelGestures(surface, async cmd => {
        const response = sendWebCmd(cmd);
        if (!response?.pressed?.length) return;
        await forwardChain;
        if (disposed) return;
        clearTimeout(hydrateDebounceTimer);
        await hydrateFromWorkspace({force:true});
      });
    }
    panelDrag?.refresh();
    if (!inView && features.has('data-in-view')) inView = inViewReports(surface, sendWebCmd);
    inView?.refresh();
    if (features.has('data-drop-ev') || features.has('w-drag-source')) {
      disposeDrops ??= resourceDrops(surface, sendWebCmd, dragPane, handle);
    } else if (disposeDrops) {
      disposeDrops();
      disposeDrops = null;
    }
    if (features.has('data-guide-for')) {
      edges ??= edgeGestures(surface, sendWebCmd);
      edges.refresh();
    } else if (edges) {
      edges.dispose();
      edges = null;
    }
    if (features.has('data-portrait') && engine?.mod.web_media) {
      localImages ??= localPictures(surface, key => engine.mod.web_media(handle, key));
      localImages.refresh();
    } else if (localImages) {
      localImages.dispose();
      localImages = null;
    }
    if (!audio && features.has('data-medium') && engine?.mod.web_media) {
      audio = packageAudio(surface, key => engine.mod.web_media(handle, key), sendWebCmd, onToast);
    }
    audio?.refresh();
    tickLiveWidgets();
    enableEditableBlocks();
    if (resolvedAppId === 'so.tilo.assistant' && features.has('w-card-body')) void labelFirstSend();
    if (resolvedAppId === 'so.tilo.assistant' && features.has('data-swap="choose"')) {
      const choices = surface.querySelector('.w-swapped[data-swap="choose"]');
      if (choices) void offerModelComputer(choices);
    }
    finishModal?.();
    const autoInput = (modal ?? surface).querySelector('input[autofocus]:not([data-autofocused="1"]), textarea[autofocus]:not([data-autofocused="1"])');
    if (autoInput && (!finishModal || doc.activeElement === autoInput)) {
      if (origin && !finishModal && region.contains(autoInput) && autoInput.hasAttribute('data-field-cancel')) {
        fieldOrigins.set(autoInput, {region, origin});
        // Swapped already animates the step. In a card, reveal just the
        // editor once, without replaying the transition on each edit.
        if (!region.matches('.w-swapped')) revealSwap(autoInput, fadeDuration(autoInput));
      }
      autoInput.dataset.autofocused = '1';
      try {
        autoInput.focus({preventScroll: true});
        if (autoInput.tagName === 'INPUT' && typeof autoInput.select === 'function' && autoInput.value) {
          autoInput.select();
        }
      } catch {}
    }
    positionOpenMenus();
    if (drawer) {
      if (!surface.contains(drawer.trigger) || !surface.contains(drawer.shell) || (drawer.trigger.matches('.w-inspector-toggle') && !drawer.shell.querySelector(drawer.query))) closeDrawer(false);
      else {
        drawer.trigger.setAttribute('aria-expanded', 'true');
        drawer.swipe?.refresh();
        finishTree?.();
      }
    }
    syncInspectors(features.has('data-inspector-requested'));
    followReplies();
    if (start) {
      if (opening) welcomeDraft(movingDraft, start);
      else if (movingDraft.isConnected) settleDraft(movingDraft, start);
    }
    if (pendingSection && resolvedAppId === 'so.tilo.settings') {
      selectSectionNow(pendingSection);
    }
    onNoticesChanged?.();
    reportDocument();
    replyModels?.changed();
  }

  function sendWebCmd(cmd, {debounceForward = false, editor = null, composer = null, entry = null, question = null, note = null, submitted = null, gesture = null, cancelledAddress = null} = {}) {
    if (!engine || handle == null || disposed) return null;
    try {
      noticeGeneration += 1;
      const beforeRecord = activeRecordControl()?.dataset?.record ?? '';
      const active = gesture && cmd.kind === 'fire' && doc.defaultView.navigator.userActivation?.isActive !== false;
      const res = JSON.parse(active && engine.mod.web_gesture
        ? engine.mod.web_gesture(handle, JSON.stringify(cmd))
        : engine.mod.web_act(handle, JSON.stringify(cmd)));
      if (active && res.ok && res.pickerBusy) {
        onToast('Finish the current upload first.');
        return res;
      }
      if (active && res.ok && res.picker) {
        void chooseFiles(res.picker, gesture);
        return res;
      }
      if (active && res.ok && typeof res.copy === 'string') {
        void copyText(res.copy).then(result => {
          if (!disposed) onToast(result.ok ? 'Copied to clipboard' : result.error);
        });
      }
      if (!res.ok && editor?.type === 'range') {
        paintSlider(editor, sliderSnapshot(editor));
        switches.paint();
      }
      if (res.ok) {
        const pressed = Array.isArray(res.pressed) ? res.pressed : [];
        // The menu row disappears before the shell records where to return.
        // Hand focus back only while this rail menu still owns it.
        if (railMenu && cmd.kind === 'fire' && pressed.length === 1 && pressed[0].argument?.surface === 'workspaces'
            && normalizeActionName(pressed[0].action) === 'show-surface' && doc.hasFocus()
            && railMenu.menu.contains(doc.activeElement) && doc.activeElement.dataset.k === cmd.key) {
          railMenu.trigger.focus({preventScroll:true});
        }
        if (gesture && pressed.length === 1) {
          const [call] = pressed;
          // A pointer need not focus the button it activates. Let the shell
          // remember the actual opener before its rail is replaced.
          if (resolvedAppId === 'so.tilo.shell' && doc.hasFocus() && surface.contains(gesture)
              && gesture.matches('button[data-k]') && gesture.dataset.k === cmd.key
              && ['so.tilo.device', 'desktop'].includes(parseTargetApp(call, resolvedAppId))
              && normalizeActionName(call.action) === 'show-surface'
              && ['apps', 'launcher'].includes(call.argument?.surface)) {
            gesture.focus({preventScroll:true});
          }
          if (active && resolvedAppId === 'so.tilo.assistant' &&
              parseTargetApp(call, resolvedAppId) === 'tilo.workspace' &&
              normalizeActionName(call.action) === 'create-agent' && call.argument?.name === 'Assistant' &&
              client?.peer?.membership?.finishAssistant) {
            if (startingAssistant) return null;
            const {peer, workspace} = client;
            const opening = firstComposer();
            const submit = opening && (gesture === opening.field ||
              (gesture === opening.button && opening.button.hasAttribute('data-submit-question')));
            const field = submit ? opening.field : null;
            startingAssistant = {peer, workspace, person:peer.userPublicKey, actions:peer.actions,
              epoch:navEpoch, record:field?.dataset.record, text:field?.value.trim() ? field.value : null};
            call._startAssistant = startingAssistant;
            void labelFirstSend();
          }
          // Reserve the tab during activation, before the server creates
          // the authorization URL. A blocked popup leaves the ordinary link.
          if (active && normalizeActionName(call.action) === 'begin-sign-in' &&
              ['tilo.models','tilo.accounts'].includes(parseTargetApp(call, resolvedAppId))) {
            const tab = doc.defaultView.open('about:blank', '_blank');
            if (tab) {
              tab.opener = null;
              tab.document.title = 'Sign in';
              tab.document.body.textContent = 'Opening sign-in…';
              call._signInTab = tab;
            }
          }
          // A cross-app copy goes to this browser, inside the click.
          // Let the normal call queue resume the app with its result.
          if (call.call_id && call.app === 'so.tilo.chat' && call.action === 'copy_text') {
            call._copy = copyMessage(gesture, call.resource);
          }
        }
        const selection = res.formatted && cmd.paragraph && paragraphSelection;
        if (selection && pressed.length) {
          const {control, peer, person, workspace, origin:{record, field}} = selection;
          note = {control, peer, person, workspace, record, field, actions:peer.actions, text:control.value,
            sequence:noteDraft?.control === control ? noteDraft.sequence : {refused:false}};
        }
        if ((cmd.note || res.formatted) && pressed.length) {
          const [p] = pressed;
          if (!note || pressed.length !== 1 || p.resource !== note.record
              || !['edit-block', 'delete-block'].includes(p.action)
              || !p.argument?.block?.startsWith(note.field + '.')) {
            if (note) refuseNote(note);
            else if (client?.peer) void warnUnsaved(editorOwner());
            return null;
          }
          p._note = note;
          if (selection) textDrafts.set(note.control, note);
        }
        if (entry && pressed.length === 1) pressed[0]._entry = entry;
        if (question && pressed.length === 1) {
          const [p] = pressed;
          const provider = parseTargetApp(p, resolvedAppId);
          const direct = provider === 'so.tilo.chat' &&
            (p.action === 'write_to' || p.action === 'send_with_files');
          const thread = provider === 'so.tilo.assistant' && p.action === 'ask_in_thread';
          if ((direct || thread) && question.text && p.argument?.body === question.text) {
            sendFailure?.close?.();
            sendFailure = null;
            question.deferred = !!p.call_id;
            pendingQuestions.set(question.field, question);
            question.field.setAttribute('aria-busy', 'true');
            p._question = question;
          }
        }
        if (composer) {
          const send = pressed.find(p => p.action === 'send');
          if (send) send._composer = composer;
        }
        if (documentView && pressed.length) {
          // A provisional resource has no stable workspace identity yet.
          documentReady = false;
          documentView.changed(null);
        }
        if (selection && note) {
          if (noteDraft?.control === note.control) noteDraft = null;
          paragraphSelection = null;
        }
        const preview = cmd.kind === 'edit' && editor?.type === 'range' && client?.peer &&
          resolvedAppId === 'so.tilo.settings' && switches.range(editor, {
            ...editorOwner(), epoch:navEpoch, handle,
          }, pressed);
        if (typeof res.body === 'string') applyWebBody(res.body, {submitted, gesture, cancelledAddress});
        if (preview) preview();
        if (selection && note) restoreParagraph(selection, note);
        const createsAndOpens = pressed.some(p => p && !p.call_id && p.opens);
        const afterRecord = activeRecordControl()?.dataset?.record ?? '';
        if (
          cmd?.kind === 'open'
          || cmd?.kind === 'back'
          || (submitted && isBrowser() && frameAddress() === submitted)
          || (!createsAndOpens && afterRecord && afterRecord !== beforeRecord)
        ) {
          navEpoch += 1;
        }
        if (createsAndOpens) {
          for (const p of pressed) {
            if (p && !p.call_id && p.opens) {
              p._navEpoch = navEpoch;
              if (p.provisional && client?.peer) p._creator = editorOwner();
            }
          }
        }
        if (pressed.length) {
          if (debounceForward) queueEditPressed(pressed, editor);
          else {
            flushPendingEditPressed();
            void forwardPressed(pressed);
          }
        }
      } else if (note) {
        refuseNote(note);
      } else if (res.message) {
        console.error('tilolang-web web_act refused:', res.message);
        onToast(formatFriendlyError('', res.message));
      }
      return res;
    } catch (err) {
      if (note) refuseNote(note);
      else console.error('tilolang-web web_act error:', err);
      return null;
    }
  }

  function dismissModalBackdrop(backdrop) {
    if (backdrop.hasAttribute('data-panel-layer')) {
      const panel = backdrop.querySelector(':scope > .w-panel[data-panel-dismiss][data-k]');
      if (!panel || panel !== modal) return false;
      sendWebCmd({kind:'fire', key:panel.dataset.k, event:'dismiss'});
      return true;
    }
    const form = backdrop.querySelector('form.w-modal[data-form-id], form[data-a="form_submit"][data-form-id]');
    if (form) {
      sendWebCmd({kind: 'form_cancel', form: Number(form.dataset.formId)});
      return true;
    }
    const decline = backdrop.querySelector('button[data-a="answer"][data-val="decline"], button[data-cmd="ask_answer"][data-answer="no"]');
    if (decline) {
      decline.click();
      return true;
    }
    const dismissBtn = backdrop.querySelector('[data-ev="dismiss"], [data-ev="act_secondary"], .w-modal-actions button.secondary');
    if (dismissBtn) {
      dismissBtn.click();
      return true;
    }
    const modalEl = backdrop.querySelector('.w-modal[data-k]');
    if (modalEl?.dataset?.k) {
      sendWebCmd({kind: 'fire', key: modalEl.dataset.k, event: 'dismiss'});
      return true;
    }
    return false;
  }

  // A person card or submenu inside the sheet also owns app menu state.
  surface.addEventListener('toggle', ev => {
    const tools = ev.target;
    if (ev.newState !== 'closed') return;
    if (tools.matches('details.w-overflow-menu:not([open])')) {
      for (const group of tools.querySelectorAll('details.w-menu-group[open]')) group.open = false;
    }
    if (!tools.matches('.w-msg > .w-hover-toolbar[popover]')) return;
    if (tools.querySelector(':scope > .w-menu-wrap.open')) sendWebCmd({kind: 'menu_close'});
    // Let native dismissal return focus immediately. Keep the excerpt and
    // sheet layout for the exit, even if the app redraws the message.
    function restoreToolbar() {
      if (tools.matches(':popover-open')) return;
      tools.removeAttribute('aria-orientation');
      delete tools.dataset.excerpt;
      delete tools.dataset.stamp;
      tools.removeAttribute('popover');
    }
    const exit = tools.getAnimations().find(a => a.transitionProperty === 'overlay');
    if (exit) exit.finished.then(restoreToolbar, restoreToolbar);
    else restoreToolbar();
  }, true);

  // Clipboard writes must start in the click gesture. A streamed reply may
  // replace the code while the browser is waiting for permission.
  async function copyMessage(control, resource) {
    const button = control.closest('button.icon-only[data-icon="copy"]');
    if (button) copies.clear(button);
    const menu = control.closest('[data-menu-for]')?.dataset.menuFor;
    const message = control.closest('.w-msg') ?? (menu &&
      surface.querySelector('.w-msg[data-ctx-menu="' + CSS.escape(menu) + '"]'));
    if (!message || !surface.contains(message) ||
        toPublishedResourceAddress('so.tilo.chat', message.dataset.resource) !== resource) {
      return {ok:false, error:'The message changed. Try copying it again.'};
    }
    // Copy the answer as read. Exclude quotes, attribution, activity and
    // code-block controls, retaining the whitespace inside code.
    const text = [...message.querySelectorAll(':scope > .w-reading')].map(article =>
      [...article.children].filter(el => el.getClientRects().length).map(el =>
        el.matches('.w-code-block') ? el.querySelector('code')?.textContent : el.innerText
      ).join('\n\n')
    ).join('\n\n');
    if (!text) return {ok:false, error:'No message text to copy.'};
    const source = message.dataset.resource;
    const content = () => [...message.querySelectorAll(':scope > .w-reading')].map(el => el.textContent).join('\n');
    const original = button && content();
    const feedback = button && copies.beginIcon(button, () => message.contains(button) &&
      message.dataset.resource === source && content() === original);
    const result = await copyText(text);
    feedback?.finish(result.ok);
    return result;
  }

  async function copyText(text) {
    try {
      await doc.defaultView.navigator.clipboard.writeText(text);
      return {ok:true, output:null};
    } catch {
      return {ok:false, error:'Could not copy to clipboard'};
    }
  }

  const copies = readingCopies(surface, onToast);

  // Click handling for direct `WebUiPage` elements
  // Close native overflow menus even when the action handler returns early.
  surface.addEventListener('click', ev => {
    for (const menu of surface.querySelectorAll('details.w-overflow-menu[open]')) {
      if (menu.contains(ev.target)) {
        if (ev.target.closest('[data-a="menu_toggle"], [data-menu-toggle]')) continue;
        if (!ev.target.closest('button')) {
          if (ev.target.closest('summary') && menu.querySelector('.w-menu-wrap.open')) sendWebCmd({kind:'menu_close'});
          continue;
        }
      } else if (menu.querySelector('.w-menu-wrap.open')) {
        sendWebCmd({kind:'menu_close'});
      }
      menu.open = false;
    }
  }, true);

  let revealed = null;
  function maskSecret() {
    if (!revealed) return;
    visibleSecrets.delete(revealed);
    revealed.type = 'password';
    revealed = null;
    doc.defaultView.removeEventListener('blur', maskSecret);
    doc.defaultView.removeEventListener('pagehide', maskSecret);
    doc.removeEventListener('visibilitychange', maskSecret);
  }

  surface.addEventListener('click', ev => {
    const toggle = ev.target.closest?.('.w-secret-toggle');
    if (toggle) {
      ev.stopPropagation();
      const input = toggle.parentElement.querySelector('input');
      if (!input || input.disabled || toggle.disabled) return;
      const hide = visibleSecrets.has(input);
      maskSecret();
      if (hide) return;
      if (doc.activeElement !== input) toggle.focus({preventScroll: true});
      if (!toggle.parentElement?.contains(doc.activeElement)) return;
      revealed = input;
      visibleSecrets.set(input, maskSecret);
      input.type = 'text';
      doc.defaultView.addEventListener('blur', maskSecret);
      doc.defaultView.addEventListener('pagehide', maskSecret);
      doc.addEventListener('visibilitychange', maskSecret);
      return;
    }
    const heading = ev.target.closest?.('.w-list-group[open] > summary');
    if (heading) revealOverviewRow(heading);
    const navToggle = ev.target.closest?.('[data-tree-toggle]');
    if (navToggle) {
      ev.stopPropagation();
      navBranch(navToggle, true);
      return;
    }
    const branch = ev.target.closest?.('.w-tree-fold')?.parentElement;
    if (branch) {
      ev.stopPropagation();
      toggleBranch(branch);
      return;
    }
    const stopEl = ev.target?.closest?.('[data-stop-prop]');
    // Passive readings belong to the row. Preserve the event boundary
    // around trailing controls, including their labels and empty space.
    const reading = stopEl?.classList.contains('w-row-trail') &&
      !stopEl.querySelector('button,a,input,select,textarea,[tabindex],[contenteditable],[data-ev],[data-a]');
    const stopPropActive = Boolean(stopEl && !reading && stopEl.dataset.stopProp !== 'false');
    if (stopPropActive) ev.stopPropagation();

    // Link on demand so repeated panes need no document-wide IDs. The browser
    // owns dismissal, focus return and the relationship to the trigger.
    const more = ev.target?.closest?.('.w-msg-more');
    if (more) {
      const tools = more.closest('.w-msg')?.querySelector(':scope > .w-hover-toolbar');
      if (tools) {
        identifyMessage(tools);
        tools.popover = 'auto';
        more.popoverTargetElement = tools;
      }
      return;
    }
    const action = ev.target?.closest?.('.w-msg > .w-hover-toolbar[popover] button');
    if (action && !action.matches('[data-a="menu_toggle"], [data-menu-toggle]')) {
      action.closest('.w-hover-toolbar').hidePopover();
    }

    // Backdrop click outside `.w-modal` dismisses the modal cleanly
    if (ev.target?.classList?.contains?.('w-modal-backdrop') || ev.target?.hasAttribute?.('data-panel-layer')) {
      ev.preventDefault();
      dismissModalBackdrop(ev.target);
      return;
    }

    // Notice dismiss button (`[data-dismiss-notice]` or `.w-notice-dismiss`)
    const dismissNoticeEl = ev.target?.closest?.('[data-dismiss-notice], .w-notice-dismiss');
    if (dismissNoticeEl) {
      ev.preventDefault();
      ev.stopPropagation();
      const noticeEl = dismissNoticeEl.closest('.w-notice');
      let idx = Number(dismissNoticeEl.dataset.dismissNotice ?? dismissNoticeEl.dataset.index);
      if (!Number.isFinite(idx) && noticeEl?.parentElement) {
        idx = [...noticeEl.parentElement.children].indexOf(noticeEl);
      }
      sendWebCmd({a: 'dismiss_notice', kind: 'dismiss_notice', index: Number.isFinite(idx) && idx >= 0 ? idx : 0});
      if (noticeEl?.isConnected) noticeEl.remove();
      onNoticesChanged?.();
      return;
    }

    // Split-stage open-beside trigger (`[data-split-open]`, `[data-open-beside]`)
    const splitEl = ev.target?.closest?.('[data-split-open], [data-open-beside]');
    if (splitEl) {
      ev.preventDefault();
      ev.stopPropagation();
      const payload = {
        app: splitEl.dataset.splitApp || splitEl.dataset.splitOpen || splitEl.dataset.openBeside || '',
        resource: splitEl.dataset.splitResource || splitEl.dataset.open || '',
        record: splitEl.dataset.splitRecord || '',
        section: splitEl.dataset.splitSection || '',
        title: splitEl.dataset.splitTitle || splitEl.getAttribute('title') || '',
      };
      if (typeof onSplitOpen === 'function') {
        onSplitOpen(payload);
      } else {
        onSessionAction?.({action: 'open-split', argument: payload});
      }
      return;
    }

    if (copies.handle(ev)) return;

    const dlEl = ev.target?.closest?.('[data-download], [data-content-ref]');
    if (dlEl) {
      const ref = dlEl.dataset.contentRef || dlEl.dataset.download;
      if (ref) {
        ev.preventDefault();
        void triggerDownload(ref, dlEl.dataset.fileName || dlEl.getAttribute('download') || '');
        return;
      }
    }

    const formCancelEl = ev.target?.closest?.('[data-a="form_cancel"]');
    if (formCancelEl) {
      ev.preventDefault();
      const formEl = formCancelEl.closest('form.w-modal[data-form-id], form[data-a="form_submit"][data-form-id]');
      sendWebCmd({kind: 'form_cancel', form: formEl ? Number(formEl.dataset.formId) : undefined});
      return;
    }

    const answerEl = ev.target?.closest?.('[data-a="answer"][data-val]');
    if (answerEl) {
      ev.preventDefault();
      sendWebCmd({kind: 'answer', val: answerEl.dataset.val});
      return;
    }

    const listBack = ev.target?.closest?.('.w-list-back');
    if (listBack) {
      const columns = listBack.closest('.w-nav-columns');
      const list = [...columns.querySelectorAll(':scope > .w-nav-overview .w-vlist[data-open-item]')]
        .find(el => el.dataset.k === listBack.dataset.list);
      if (!list) return;
      const current = list.querySelector('.w-open-item[aria-current]');
      sendWebCmd({kind:'fire', key:list.dataset.k, event:'closed'});
      if (current?.isConnected) openOverviewRow(current, true);
      return;
    }
    const row = ev.target?.closest?.('.w-list-row');
    if (row && !stopPropActive && !ev.target.closest('a, input, select, textarea, button:not(.w-open-item), [data-ev], [contenteditable]')) {
      const open = row.querySelector(':scope > .w-row-main > .w-row-title-line > .w-open-item');
      if (open) {
        const item = row.closest('.w-list-item');
        const list = item.closest('.w-vlist');
        // Activating a resource can replace the entire nested collection.
        // Keep the owning columns before dispatch so focus follows the page.
        const columns = list.closest('.w-nav-columns');
        const owner = columns.parentElement.closest('.w-nav-columns.showing-item') ?? columns;
        const activate = list.dataset.opensItem === 'activate';
        sendWebCmd({kind:'fire', key:list.dataset.k, event:activate ? 'activate' : 'opened', row:item.dataset.k});
        const back = owner.querySelector(activate ? ':scope > .w-nav-main .w-detail-back'
          : ':scope > .w-nav-main > .w-nav-head .w-list-back');
        if (back?.getClientRects().length) back.focus({preventScroll:true});
        return;
      }
    }

    const backEl = ev.target?.closest?.('[data-a="back"]');
    if (backEl) {
      ev.preventDefault();
      // A pointer press on a button can leave focus on the document in
      // WebKit. Never take focus from another control or a different tab.
      const pointerBack = ev.isTrusted && ev.detail > 0 && doc.activeElement === doc.body;
      const covered = isBrowser() && windowBar?.selected() && (doc.activeElement === backEl || pointerBack)
        && surface.querySelector('[data-covered-page]');
      const opener = covered?.dataset?.coveredTrigger;
      const current = backEl.closest('.w-nav-shell')?.parentElement.closest('.w-nav-columns.showing-item')
        ?.querySelector(':scope > .w-nav-overview .w-open-item[aria-current]');
      sendWebCmd({kind: 'back'});
      if (current?.isConnected) openOverviewRow(current, true);
      if (covered?.isConnected && !covered.inert && doc.hasFocus() && doc.activeElement === doc.body && windowBar?.selected()) {
        const trigger = opener && surface.querySelector(`button[data-k="${CSS.escape(opener)}"][aria-haspopup=menu]`);
        (trigger || addressField())?.focus({preventScroll:true});
      }
      return;
    }

    const menuToggle = ev.target?.closest?.('[data-menu-toggle], [data-a="menu_toggle"]');
    if (menuToggle) {
      ev.stopPropagation();
      ctxMenuAnchor = null;
      const key = menuToggle.dataset.menuToggle || menuToggle.dataset.k;
      if (key) sendWebCmd({kind: 'menu_toggle', key});
      return;
    }

    const cmdEl = ev.target?.closest?.('[data-cmd]');
    if (cmdEl) {
      const kind = cmdEl.dataset.cmd;
      const payload = {kind};
      if (cmdEl.dataset.lvl) payload.level = cmdEl.dataset.lvl;
      if (cmdEl.dataset.k) payload.key = cmdEl.dataset.k;
      if (cmdEl.dataset.form) payload.form = Number(cmdEl.dataset.form);
      if (cmdEl.dataset.answer) payload.answer = cmdEl.dataset.answer;
      sendWebCmd(payload);
      return;
    }

    const drawerOpenBtn = ev.target?.closest?.('[data-drawer-open="true"]:not(.w-nav-shell)');
    if (drawerOpenBtn) {
      const shell = drawerOpenBtn.closest('.w-nav-shell') || surface.querySelector('.w-nav-shell');
      openDrawer(shell, drawerOpenBtn);
      return;
    }

    const drawerClose = ev.target?.closest?.('[data-drawer-close="true"]');
    if (drawerClose) {
      closeDrawer();
      return;
    }

    const inspectorToggle = ev.target?.closest?.('[data-a="toggle_inspector"]');
    if (inspectorToggle) {
      openDrawer(inspectorToggle.closest('.w-nav-shell.has-inspector'), inspectorToggle);
      return;
    }
    const drawerToggle = ev.target?.closest?.('[data-drawer-toggle="true"], [data-a="toggle_sidebar"]');
    if (drawerToggle) {
      const shell = drawerToggle.closest('.w-nav-shell.has-sidebar');
      if (shell) {
        const sidebar = shell.querySelector(drawerQuery);
        if (shell.clientWidth <= 768 || (sidebar && doc.defaultView.getComputedStyle(sidebar).position === 'absolute')) {
          if (drawer?.shell === shell) closeDrawer();
          else openDrawer(shell, drawerToggle);
        } else {
          const cur = shell.getAttribute('data-sidebar-collapsed');
          if (cur === '1' || cur === 'true') shell.removeAttribute('data-sidebar-collapsed');
          else shell.setAttribute('data-sidebar-collapsed', '1');
        }
      }
      return;
    }

    const openEl = ev.target?.closest?.('[data-a="open"][data-open]');
    if (openEl && (!stopPropActive || openEl === stopEl || stopEl.contains(openEl))) {
      sendWebCmd({
        kind: 'open',
        key: openEl.dataset.k || '',
        open: openEl.dataset.open,
      });
      return;
    }

    const toggleEl = ev.target?.closest?.('[data-bind="toggle"], [data-a="toggle"]');
    if (toggleEl) {
      const isInput = toggleEl.tagName === 'INPUT';
      const checked = isInput
        ? Boolean(toggleEl.checked)
        : toggleEl.getAttribute('aria-checked') !== 'true';
      if (resolvedAppId === 'so.tilo.settings' && isInput && client?.peer &&
          toggleEl.matches('input[type=checkbox][role=switch]')) {
        switches.activate(toggleEl, {
          epoch:navEpoch, handle, peer:client.peer, person:client.peer.userPublicKey, workspace:client.workspace,
        }, sendWebCmd, scheduleHydrate);
        return;
      }
      sendWebCmd({
        kind: 'toggle',
        level: toggleEl.dataset.lvl || 'root',
        key: toggleEl.dataset.k,
        checked,
      });
      return;
    }

    const swatchEl = ev.target?.closest?.('[data-bind="edit"][data-val], [data-a="edit"][data-val]');
    if (swatchEl) {
      sendWebCmd({
        kind: 'edit',
        level: swatchEl.dataset.lvl || 'root',
        key: swatchEl.dataset.k,
        text: swatchEl.dataset.val,
        mode: 'edit',
      });
      return;
    }

    const evEl = ev.target?.closest?.('[data-ev][data-k]');
    if (evEl) {
      if (stopPropActive && evEl !== stopEl && evEl.contains(stopEl)) {
        return;
      }
      // A file row selects on the first click. Enter and a second click
      // still reach the row's own activation, as do nested action buttons.
      if (ev.detail === 1 && evEl.matches('.w-list-row[data-ev="activate"]')) {
        const row = evEl.closest('[data-list-value]');
        const list = row?.parentElement;
        if (list?.matches('.w-vlist[data-select-value]') && evEl.closest('.w-vlist') === list) {
          const value = row.dataset.listValue;
          const base = {kind: 'fire', key: list.dataset.k, level: list.dataset.lvl || 'root'};
          if (list.hasAttribute('data-select-many') && (ev.metaKey || ev.ctrlKey || ev.shiftKey)) {
            const rows = [...list.querySelectorAll(':scope > [data-list-value]')];
            const anchor = rows.findIndex(el => el.hasAttribute('aria-current'));
            const index = rows.indexOf(row);
            const range = ev.shiftKey && anchor >= 0;
            const selected = rows.filter((el, i) => range
              ? i >= Math.min(index, anchor) && i <= Math.max(index, anchor)
              : el.hasAttribute('aria-current') !== (el === row));
            sendWebCmd({...base, event: 'selected_values', value: selected.map(el => el.dataset.listValue)});
          } else {
            sendWebCmd({...base, event: 'select_value', value});
          }
          return;
        }
      }
      const cmd = {
        kind: 'fire',
        level: evEl.dataset.lvl || 'root',
        key: evEl.dataset.k,
        event: evEl.dataset.ev,
      };
      if (evEl.hasAttribute('data-emoji-picker')) {
        const row = evEl.closest('.w-msg')?.dataset.row;
        const record = evEl.dataset.record;
        const current = () => surface.contains(evEl) && evEl.dataset.k === cmd.key &&
          evEl.dataset.record === record && evEl.closest('.w-msg')?.dataset.row === row && !evEl.disabled;
        const dialog = chooseEmoji(host, evEl, engine.mod.web_emoji, value => {
          if (current()) void activate(evEl, {...cmd, value});
        });
        const open = {close:() => dialog.close(), refresh:() => { if (!current()) dialog.close(); }};
        emojiPicker = open;
        dialog.addEventListener('close', () => { if (emojiPicker === open) emojiPicker = null; });
        return;
      }
      if (evEl.matches('input[type="checkbox"][data-ev="check"]')) {
        cmd.value = evEl.checked;
      } else if (evEl.matches('summary.w-disclosure-header[data-ev="toggle"]')) {
        const details = evEl.parentElement;
        cmd.value = !details.open;
        // A controlled row gets its contents from the app response.
        if (details.hasAttribute('data-expanded')) ev.preventDefault();
      } else if (evEl.matches('.w-drawing[data-ev="press"]')) {
        const shape = ev.target.closest('[data-idx]');
        if (!shape) return;
        cmd.value = Number(shape.dataset.idx);
      } else if (evEl.dataset.evVal !== undefined) cmd.value = evEl.dataset.evVal;
      else if (evEl.dataset.val !== undefined) cmd.value = evEl.dataset.val;
      else if (evEl.dataset.evInt !== undefined) cmd.value = Number(evEl.dataset.evInt);
      if (evEl.classList.contains('w-nav-item')) {
        if (drawer?.shell.contains(evEl)) closeDrawer();
      }
      void activate(evEl, cmd);
      return;
    }

    if (windowBar && ev.isTrusted && !ev.defaultPrevented) {
      const search = ev.target.closest?.('button[data-a="search"]');
      if (search && windowBar.selected()) windowBar.explainSearch?.(search, onToast);
    }
    // Clicking anywhere outside an open menu closes it cleanly
    if (surface.querySelector('.w-menu-wrap.open, .w-menu-popup[data-menu-for]') && !ev.target?.closest?.('.w-menu-wrap, .w-menu-popup, .w-overflow-menu')) {
      ctxMenuAnchor = null;
      sendWebCmd({kind: 'menu_close'});
    }
  });

  // Right-click context menu on any NavItem or ListItem declaring a `part menu:` in tilolang
  surface.addEventListener('contextmenu', ev => {
    if (ev.defaultPrevented || ev.target.closest?.('.w-menu-popup')) return;
    const target = ev.target;
    if (target?.closest?.('input, textarea, select, [contenteditable="true"]')) return;
    const ctxEl = target?.closest?.('[data-ctx-menu]');
    if (!ctxEl) return;
    const key = ctxEl.dataset?.ctxMenu;
    if (!key) return;
    ev.preventDefault();
    ev.stopPropagation();
    ctxMenuAnchor = ctxEl.matches('.w-layer:has(> .w-magnify)') ? null : {key, x: ev.clientX, y: ev.clientY};
    sendWebCmd({kind: 'menu_open', key});
  });

  // ── Interactive heavy Web surfaces (Map, Sheet, Terminal, Curve, Crop, Paint, Clock, Countdown) ──
  function mercatorProject(lat, lon, zoom) {
    const n = Math.pow(2, zoom);
    const rad = Math.max(-85.0511, Math.min(85.0511, lat)) * Math.PI / 180;
    const x = ((lon + 180) / 360) * n;
    const y = (1 - Math.log(Math.tan(rad) + 1 / Math.cos(rad)) / Math.PI) * 0.5 * n;
    return [x, y];
  }
  function mercatorUnproject(x, y, zoom) {
    const n = Math.pow(2, zoom);
    const lon = (x / n) * 360 - 180;
    const latRad = Math.atan(Math.sinh(Math.PI * (1 - (2 * y) / n)));
    return [latRad * 180 / Math.PI, lon];
  }
  function rebuildMapTiles(mapEl, lat, lon, zoom) {
    const tilesHost = mapEl.querySelector('.w-map-tiles');
    if (!tilesHost) return;
    const tpl = mapEl.dataset.basemap || 'https://tile.openstreetmap.org/%z/%x/%y.png';
    const z = Math.max(1, Math.min(19, Math.round(zoom)));
    const maxTile = (1 << z) - 1;
    const [tcx, tcy] = mercatorProject(lat, lon, z);
    const bx = Math.floor(tcx);
    const by = Math.floor(tcy);
    const fx = tcx - bx;
    const fy = tcy - by;
    const frag = doc.createDocumentFragment();
    for (let dy = -1; dy <= 1; dy++) {
      for (let dx = -2; dx <= 2; dx++) {
        const tx = ((bx + dx) % (maxTile + 1) + (maxTile + 1)) % (maxTile + 1);
        const ty = by + dy;
        if (ty < 0 || ty > maxTile) continue;
        const img = doc.createElement('img');
        img.className = 'w-map-tile';
        img.alt = '';
        img.decoding = 'async';
        img.src = tpl.replace('%z', String(z)).replace('%x', String(tx)).replace('%y', String(ty));
        const lx = Math.round((dx - fx) * 256);
        const ly = Math.round((dy - fy) * 256);
        img.style.transform = `translate(calc(50% + ${lx}px), calc(50% + ${ly}px))`;
        frag.appendChild(img);
      }
    }
    tilesHost.style.transform = '';
    tilesHost.replaceChildren(frag);
    const coordsEl = mapEl.querySelector('.w-map-coords');
    if (coordsEl) coordsEl.textContent = `${lat.toFixed(4)}, ${lon.toFixed(4)} · z${z}`;
  }

  let activeDrag = null;
  surface.addEventListener('pointerdown', ev => {
    if (ev.button !== 0) return;
    if (ev.target.hasAttribute?.('data-panel-layer')) {
      // Keep focus in the panel until dismissal returns it to its opener.
      ev.preventDefault();
      return;
    }

    const toggle = ev.target.closest?.('.w-secret-toggle');
    if (toggle) {
      // Keep the cursor and mobile keyboard in the field during a peek.
      if (doc.activeElement === toggle.parentElement.querySelector('input')) ev.preventDefault();
      return;
    }

    // Capture the selection on blur before the pointer can move it.
    // Some browsers leave the editor focused on toolbar presses.
    if (resolvedAppId === 'so.tilo.notes' && ev.target.closest?.('.w-toolbar')
        && surface.contains(doc.activeElement) && boundEditor(doc.activeElement)?.matches?.(noteEditor)) {
      doc.activeElement.blur();
    }

    // 1. CurveEditor control point drag
    const curvePt = ev.target?.closest?.('.w-curve-pt');
    if (curvePt) {
      const svg = curvePt.closest('.w-curve-svg');
      const wrap = curvePt.closest('.w-curve-editor');
      if (svg && wrap) {
        ev.preventDefault();
        activeDrag = {kind: 'curve', svg, wrap, pt: curvePt};
        curvePt.setPointerCapture?.(ev.pointerId);
        return;
      }
    }

    // 2. CropEditor handle drag
    const cropHandle = ev.target?.closest?.('.w-crop-handle');
    if (cropHandle) {
      const editor = cropHandle.closest('.w-crop-editor');
      const box = cropHandle.closest('.w-crop-box');
      if (editor && box) {
        ev.preventDefault();
        const corner = ['nw', 'ne', 'sw', 'se'].find(c => cropHandle.classList.contains(c)) || 'se';
        activeDrag = {kind: 'crop', editor, box, corner};
        cropHandle.setPointerCapture?.(ev.pointerId);
        return;
      }
    }

    // 3. PaintSurface 2D canvas drawing
    const paintCanvas = ev.target?.closest?.('canvas.w-paint-surface');
    if (paintCanvas) {
      const ctx2d = paintCanvas.getContext?.('2d');
      if (ctx2d) {
        const rect = paintCanvas.getBoundingClientRect();
        const sx = paintCanvas.width / Math.max(1, rect.width);
        const sy = paintCanvas.height / Math.max(1, rect.height);
        const x = (ev.clientX - rect.left) * sx;
        const y = (ev.clientY - rect.top) * sy;
        ctx2d.strokeStyle = getComputedStyle(doc.documentElement).getPropertyValue('--tilo-accent').trim() || '#5b8cff';
        ctx2d.lineWidth = 3;
        ctx2d.lineCap = 'round';
        ctx2d.lineJoin = 'round';
        ctx2d.beginPath();
        ctx2d.moveTo(x, y);
        activeDrag = {kind: 'paint', canvas: paintCanvas, ctx2d};
        paintCanvas.setPointerCapture?.(ev.pointerId);
        return;
      }
    }

    // 4. Map drag-to-pan
    const mapEl = ev.target?.closest?.('.w-map.world');
    if (mapEl && !ev.target?.closest?.('button, input, a')) {
      const lat = Number(mapEl.dataset.lat);
      const lon = Number(mapEl.dataset.lon);
      const zoom = Number(mapEl.dataset.zoom || 13);
      if (Number.isFinite(lat) && Number.isFinite(lon)) {
        ev.preventDefault();
        activeDrag = {kind: 'map', mapEl, startX: ev.clientX, startY: ev.clientY, lat, lon, zoom, dx: 0, dy: 0};
        mapEl.setPointerCapture?.(ev.pointerId);
      }
    }
  });

  surface.addEventListener('pointermove', ev => {
    if (!activeDrag) return;
    if (activeDrag.kind === 'map') {
      activeDrag.dx = ev.clientX - activeDrag.startX;
      activeDrag.dy = ev.clientY - activeDrag.startY;
      const tiles = activeDrag.mapEl.querySelector('.w-map-tiles');
      if (tiles) tiles.style.transform = `translate(${activeDrag.dx}px, ${activeDrag.dy}px)`;
    } else if (activeDrag.kind === 'paint') {
      const rect = activeDrag.canvas.getBoundingClientRect();
      const sx = activeDrag.canvas.width / Math.max(1, rect.width);
      const sy = activeDrag.canvas.height / Math.max(1, rect.height);
      activeDrag.ctx2d.lineTo((ev.clientX - rect.left) * sx, (ev.clientY - rect.top) * sy);
      activeDrag.ctx2d.stroke();
    } else if (activeDrag.kind === 'curve') {
      const rect = activeDrag.svg.getBoundingClientRect();
      const vb = activeDrag.svg.viewBox.baseVal;
      const nx = Math.max(0, Math.min(1, (ev.clientX - rect.left) / Math.max(1, rect.width)));
      const ny = Math.max(0, Math.min(1, (ev.clientY - rect.top) / Math.max(1, rect.height)));
      activeDrag.pt.setAttribute('cx', (nx * vb.width).toFixed(1));
      activeDrag.pt.setAttribute('cy', (ny * vb.height).toFixed(1));
      const pts = [...activeDrag.svg.querySelectorAll('.w-curve-pt')].map(c => [Number(c.getAttribute('cx')), Number(c.getAttribute('cy'))]);
      const path = activeDrag.svg.querySelector('path');
      if (path && pts.length >= 2) {
        path.setAttribute('d', pts.map((p, i) => `${i === 0 ? 'M' : 'L'}${p[0].toFixed(1)} ${p[1].toFixed(1)}`).join(' '));
      }
    } else if (activeDrag.kind === 'crop') {
      const rect = activeDrag.editor.getBoundingClientRect();
      const px = Math.max(0, Math.min(100, ((ev.clientX - rect.left) / Math.max(1, rect.width)) * 100));
      const py = Math.max(0, Math.min(100, ((ev.clientY - rect.top) / Math.max(1, rect.height)) * 100));
      let l = parseFloat(activeDrag.box.style.left) || 0;
      let t = parseFloat(activeDrag.box.style.top) || 0;
      let r = l + (parseFloat(activeDrag.box.style.width) || 100);
      let b = t + (parseFloat(activeDrag.box.style.height) || 100);
      if (activeDrag.corner.includes('w')) l = Math.min(r - 5, px);
      if (activeDrag.corner.includes('e')) r = Math.max(l + 5, px);
      if (activeDrag.corner.includes('n')) t = Math.min(b - 5, py);
      if (activeDrag.corner.includes('s')) b = Math.max(t + 5, py);
      activeDrag.box.style.left = `${l.toFixed(2)}%`;
      activeDrag.box.style.top = `${t.toFixed(2)}%`;
      activeDrag.box.style.width = `${(r - l).toFixed(2)}%`;
      activeDrag.box.style.height = `${(b - t).toFixed(2)}%`;
    }
  });

  surface.addEventListener('pointerup', () => {
    if (!activeDrag) return;
    const drag = activeDrag;
    activeDrag = null;
    if (drag.kind === 'map' && (Math.abs(drag.dx) > 3 || Math.abs(drag.dy) > 3)) {
      const [cx, cy] = mercatorProject(drag.lat, drag.lon, drag.zoom);
      const [nLat, nLon] = mercatorUnproject(cx - drag.dx / 256, cy - drag.dy / 256, drag.zoom);
      drag.mapEl.dataset.lat = nLat.toFixed(5);
      drag.mapEl.dataset.lon = nLon.toFixed(5);
      rebuildMapTiles(drag.mapEl, nLat, nLon, drag.zoom);
      if (drag.mapEl.dataset.k) {
        const camZoom = Math.pow(2, drag.zoom - 12);
        sendWebCmd({kind: 'fire', key: drag.mapEl.dataset.k, event: 'rest', value: [nLat, nLon, camZoom, nLat + 0.05, nLat - 0.05, nLon + 0.05, nLon - 0.05]});
      }
    } else if (drag.kind === 'curve' && drag.wrap.dataset.k) {
      const vb = drag.svg.viewBox.baseVal;
      const flat = [];
      for (const c of drag.svg.querySelectorAll('.w-curve-pt')) {
        flat.push(Number(c.getAttribute('cx')) / Math.max(1, vb.width));
        flat.push(1 - Number(c.getAttribute('cy')) / Math.max(1, vb.height));
      }
      sendWebCmd({kind: 'fire', key: drag.wrap.dataset.k, event: 'change', value: flat});
    } else if (drag.kind === 'crop' && drag.editor.dataset.k) {
      const l = (parseFloat(drag.box.style.left) || 0) / 100;
      const t = (parseFloat(drag.box.style.top) || 0) / 100;
      const r = l + (parseFloat(drag.box.style.width) || 100) / 100;
      const b = t + (parseFloat(drag.box.style.height) || 100) / 100;
      sendWebCmd({kind: 'fire', key: drag.editor.dataset.k, event: 'change', value: [l, t, r, b]});
    }
  });

  // An ordinary wheel can traverse a single row of controls. Keep native
  // horizontal gestures, zoom, and scrolling the surrounding page at a stop.
  surface.addEventListener('wheel', ev => {
    if (ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.shiftKey) return;
    const strip = ev.target.closest?.('.w-scroll, .document-tools > .w-toolbar, .w-board');
    if (dock && strip?.matches('.w-chrome-body .strip:has(.w-magnify)')) return dock.wheel(ev, strip);
    if (Math.abs(ev.deltaX) >= Math.abs(ev.deltaY)) return;
    if (!strip?.matches('.strip.across, .w-toolbar, .w-board') || strip.scrollWidth <= strip.clientWidth) return;
    const before = strip.scrollLeft;
    const step = ev.deltaMode === 1 ? 16 : ev.deltaMode === 2 ? strip.clientWidth : 1;
    if (strip.matches('.w-board')) {
      // Keep native horizontal swipes and never turn a long column's
      // vertical scroll into a sideways jump at its last card.
      const body = ev.target.closest('.w-board-col-body');
      if (ev.deltaX || strip.hasAttribute('data-moving') || (body && body.scrollHeight > body.clientHeight) ||
          ev.target.closest('input,textarea,select,[contenteditable]')) return;
      const [first, second] = strip.children;
      const pitch = second ? Math.abs(second.offsetLeft - first.offsetLeft) : 0;
      if (scrollSnappedStrip(strip, ev.deltaY * step, ev.timeStamp, pitch)) ev.preventDefault();
      return;
    }
    if (tools && strip.matches('.document-tools[data-slots] > .w-toolbar')) {
      if (scrollSnappedStrip(strip, ev.deltaY * step, ev.timeStamp)) ev.preventDefault();
      return;
    }
    const direction = strip.matches(':dir(rtl)') ? -1 : 1;
    strip.scrollLeft += direction * ev.deltaY * step;
    if (strip.scrollLeft !== before) ev.preventDefault();
  }, {passive: false});

  // Map wheel zoom
  surface.addEventListener('wheel', ev => {
    const mapEl = ev.target?.closest?.('.w-map.world');
    if (!mapEl) return;
    const lat = Number(mapEl.dataset.lat);
    const lon = Number(mapEl.dataset.lon);
    if (!Number.isFinite(lat) || !Number.isFinite(lon)) return;
    ev.preventDefault();
    const curZoom = Number(mapEl.dataset.zoom || 13);
    const nextZoom = Math.max(1, Math.min(19, curZoom + (ev.deltaY < 0 ? 1 : -1)));
    if (nextZoom === curZoom) return;
    mapEl.dataset.zoom = nextZoom.toFixed(2);
    rebuildMapTiles(mapEl, lat, lon, nextZoom);
    if (mapEl.dataset.k) {
      const camZoom = Math.pow(2, nextZoom - 12);
      sendWebCmd({kind: 'fire', key: mapEl.dataset.k, event: 'rest', value: [lat, lon, camZoom, lat + 0.05, lat - 0.05, lon + 0.05, lon - 0.05]});
    }
  }, {passive: false});

  // Sheet inline cell double-click edit
  surface.addEventListener('dblclick', ev => {
    const cell = ev.target?.closest?.('.w-sheet-cell');
    if (!cell || cell.querySelector('input')) return;
    const sheet = cell.closest('.w-sheet');
    if (sheet?.getAttribute('aria-readonly') === 'true') return;
    const orig = cell.textContent ?? '';
    const input = doc.createElement('input');
    input.type = 'text';
    input.className = 'w-sheet-editor';
    input.value = orig;
    cell.textContent = '';
    cell.appendChild(input);
    input.focus();
    input.select();
    const finish = (commit) => {
      const next = commit ? input.value : orig;
      cell.textContent = next;
      const formula = sheet?.querySelector('.w-sheet-formula');
      if (formula) formula.textContent = next;
      if (commit && next !== orig && sheet?.dataset.k) {
        sendWebCmd({kind: 'edit', key: sheet.dataset.k, text: `${cell.dataset.cell}=${next}`, mode: 'submit'});
      }
    };
    input.addEventListener('keydown', ke => {
      if (ke.key === 'Enter') { ke.preventDefault(); finish(true); }
      else if (ke.key === 'Escape') { ke.preventDefault(); finish(false); }
    });
    input.addEventListener('blur', () => finish(true), {once: true});
  });

  // Terminal live keyboard input -> echoes & forwards to connected work-taking device
  surface.addEventListener('keydown', ev => {
    const termScreen = ev.target?.closest?.('.w-terminal-screen');
    if (!termScreen) return;
    const code = termScreen.querySelector('.w-terminal-grid code');
    const term = termScreen.closest('.w-terminal');
    if (!code || !term) return;
    let buf = termScreen.dataset.inputBuf || '';
    if (ev.key === 'Enter') {
      ev.preventDefault();
      const line = buf;
      termScreen.dataset.inputBuf = '';
      const cursor = code.querySelector('.w-term-cursor');
      const prev = doc.createElement('span');
      prev.textContent = `${line}\n`;
      if (cursor) cursor.before(prev);
      const nextPrompt = doc.createElement('span');
      nextPrompt.className = 'w-term-prompt';
      nextPrompt.textContent = '~ $ ';
      if (cursor) cursor.before(nextPrompt);
      termScreen.scrollTop = termScreen.scrollHeight;
      if (line.trim() && term.dataset.k) {
        sendWebCmd({kind: 'fire', key: term.dataset.k, event: 'send', value: `${line}\n`});
      }
      return;
    }
    if (ev.key === 'Backspace') {
      ev.preventDefault();
      buf = buf.slice(0, -1);
    } else if (ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey) {
      ev.preventDefault();
      buf += ev.key;
    } else {
      return;
    }
    termScreen.dataset.inputBuf = buf;
    let live = code.querySelector('.w-term-live');
    if (!live) {
      live = doc.createElement('span');
      live.className = 'w-term-live';
      const cursor = code.querySelector('.w-term-cursor');
      if (cursor) cursor.before(live);
      else code.appendChild(live);
    }
    live.textContent = buf;
  });

  const clocks = viewTimers(surface, sendWebCmd);
  function tickLiveWidgets() {
    clearTimeout(liveWidgetTimer);
    liveWidgetTimer = null;
    if (disposed) return;
    const visible = !doc.hidden && host.style.display !== 'none';
    clocks.refresh(visible);
    if (!visible) return;
    const wait = refreshTimeWidgets(surface, locale);
    if (wait !== null) liveWidgetTimer = setTimeout(tickLiveWidgets, wait);
  }
  doc.addEventListener('visibilitychange', tickLiveWidgets);

  // A frame takes focus without a click or focusin on the outer document.
  // Close header menus here, leaving the page's click and focus alone.
  const headerMenu = '.w-nav-head .w-menu-wrap.open';
  const onWindowBlur = () => {
    if (disposed || host.style.display === 'none' || surface.closest('[inert],[hidden]')) return;
    for (const menu of surface.querySelectorAll('.w-nav-head details.w-overflow-menu[open]')) {
      menu.open = false;
    }
    if (surface.querySelector(headerMenu)) sendWebCmd({kind:'menu_close'});
  };
  doc.defaultView.addEventListener('blur', onWindowBlur);

  function applyResize(body) {
    // The engine remembers an open menu by key even if a compact layout
    // removes its button. Escape can no longer find it in that layout.
    const open = surface.querySelector(headerMenu);
    applyWebBody(body);
    if (open && !surface.querySelector(headerMenu)) sendWebCmd({kind:'menu_close'});
  }

  // Close open floating menu when clicking anywhere in the document outside this surface
  const onDocClick = ev => {
    if (!disposed && !surface.contains(ev.target)) {
      if (surface.querySelector('.w-menu-wrap.open, .w-menu-popup[data-menu-for]')) {
        ctxMenuAnchor = null;
        sendWebCmd({kind: 'menu_close'});
      }
      for (const det of surface.querySelectorAll('details.w-overflow-menu[open]')) {
        det.removeAttribute('open');
      }
    }
  };
  doc.addEventListener('click', onDocClick);

  const onDocKeydown = ev => {
    if (disposed || ev.key !== 'Escape') return;
    if (surface.querySelector('.w-menu-wrap.open, .w-menu-popup[data-menu-for]')) {
      ev.preventDefault();
      ctxMenuAnchor = null;
      sendWebCmd({kind: 'menu_close'});
    }
  };
  doc.addEventListener('keydown', onDocKeydown);

  // Handle native `<form class="w-modal" data-a="form_submit" data-form-id="...">` submit (Enter key or Submit button)
  surface.addEventListener('submit', ev => {
    const formEl = ev.target?.closest?.('form.w-modal[data-form-id], form[data-a="form_submit"][data-form-id]');
    if (!formEl) return;
    ev.preventDefault();
    flushPendingEditPressed();
    sendWebCmd({kind: 'form_submit', form: Number(formEl.dataset.formId)});
  });

  // Input & change handling for `<input>`, `<textarea>`, `<select>`, `<input type="range">`
  // A document title wraps like a heading, but commits like a text field.
  // Software keyboards can request a line break without a keydown.
  function finishTitle(field) {
    flushPendingEditPressed();
    if (field.dataset.submit === '1') {
      void activate(field, {kind:'fire', level:field.dataset.lvl || 'root',
        key:field.dataset.k, event:'submit', value:field.value});
      return;
    }
    const body = field.closest('.w-page')?.querySelector(
      '.w-block-prose[contenteditable]:not([hidden]), textarea.w-block-editor:not([hidden],:disabled,[readonly])');
    if (body && (field.compareDocumentPosition(body) & Node.DOCUMENT_POSITION_FOLLOWING)) body.focus();
    else field.blur();
  }
  const noteBefore = new WeakMap();
  surface.addEventListener('beforeinput', event => {
    if (!event.isComposing && event.target.matches?.('textarea[data-single-line]') &&
        (event.inputType === 'insertLineBreak' || event.inputType === 'insertParagraph')) {
      event.preventDefault();
      finishTitle(event.target);
      return;
    }
    const target = boundEditor(event.target);
    if (target?.dataset?.field && retirePreviousNoteEditor()) {
      event.preventDefault();
      return;
    }
    if (!target.matches?.(noteEditor)) return;
    const origin = paragraphOrigin(resolvedAppId, target);
    if (!origin) return;
    deferredProse.delete(target);
    deferredParagraphs.delete(target);
    noteBefore.set(target, origin);
  });
  // A native date can emit both input and change for each valid prefix of
  // the year. Keep the edit on its focused binding until the person finishes.
  const dateField = 'input:is([type=date],[type=time])[data-a=edit][data-k]';
  let dateEdit = null;
  function dateBinding(el) {
    const {k, lvl, field, record} = el.dataset;
    return JSON.stringify([el.type, k, lvl, field, record, el.parentElement?.closest('[data-record]')?.dataset.record]);
  }
  function liveDate(edit) {
    const {el, peer} = edit;
    return !disposed && el.isConnected && surface.contains(el) && el.matches(dateField)
      && !el.matches(':disabled, [readonly]') && !el.closest('form[data-form-id], [inert], [hidden]')
      && edit.binding === dateBinding(el) && edit.epoch === navEpoch && edit.handle === handle
      && client?.peer === peer && client?.workspace === edit.workspace
      && peer?.userPublicKey === edit.person && peer?.workspace === edit.peerWorkspace
      && peer?.resourceScope?.workspace === edit.scope;
  }
  surface.addEventListener('focusin', ({target:el, isTrusted}) => {
    if (!isTrusted || doc.activeElement !== el || !el.matches?.(dateField) || el.closest('form[data-form-id]')) return;
    const peer = client?.peer;
    dateEdit = {el, handle, binding:dateBinding(el), before:el.value, peer, epoch:navEpoch,
      workspace:client?.workspace, person:peer?.userPublicKey, peerWorkspace:peer?.workspace,
      scope:peer?.resourceScope?.workspace};
  });
  function finishDate(edit, cancel = false) {
    const {el, before, value} = edit;
    delete edit.value;
    edit.typing = false;
    if (!liveDate(edit)) return;
    if (cancel || !el.validity.valid) el.value = before;
    else if (value !== undefined && value === el.value && value !== before) {
      edit.before = value;
      const previous = forwardChain;
      sendWebCmd({kind:'edit', level:el.dataset.lvl || 'root', key:el.dataset.k, text:value, mode:'edit'});
      if (forwardChain !== previous && edit === dateEdit) {
        const pending = forwardChain;
        edit.pending = pending;
        // The queue settles on refusal too. Only a fresh reading establishes the value.
        const settle = () => {
          if (edit.pending !== pending) return;
          delete edit.pending;
          edit.receipt = pending;
          if (liveDate(edit)) scheduleHydrate();
        };
        void pending.then(settle, settle);
      }
    }
  }
  surface.addEventListener('keydown', ev => {
    const edit = dateEdit;
    if (!edit || ev.target !== edit.el || !ev.isTrusted || ev.isComposing || ev.defaultPrevented) return;
    edit.step = !ev.altKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown');
    if (/^[0-9]$/.test(ev.key) || ev.key === 'Delete' || ev.key === 'Backspace') edit.typing = true;
    if ((edit.typing || edit.value !== undefined) && (ev.key === 'Enter' || ev.key === 'Escape')) {
      ev.preventDefault();
      finishDate(edit, ev.key === 'Escape');
    }
  });
  surface.addEventListener('keyup', () => { if (dateEdit) dateEdit.step = false; });
  function dateInput(ev) {
    const el = ev.target;
    if (!el.matches?.(dateField) || el.closest('form[data-form-id]')) return false;
    const edit = dateEdit;
    if (ev.isTrusted && edit?.el === el && doc.activeElement === el && liveDate(edit)) {
      edit.value = el.value;
      // A day step and an explicit selection from the native picker are complete.
      if (edit.step || (CSS.supports('selector(:open)') && el.matches(':open'))) finishDate(edit);
    }
    return true;
  }

  surface.addEventListener('input', ev => {
    const el = boundEditor(ev.target);
    if (el?.dataset?.field && retirePreviousNoteEditor()) return;
    if (el !== ev.target) el.value = proseText(ev.target);
    // Pasting, dropping and dictation can bypass the Enter handlers.
    // Textareas expose CRLF as a single LF. Replace it one-for-one so
    // the caret is still at the end of the insertion, including emoji.
    if (el?.hasAttribute?.('data-single-line') && el.value.includes('\n')) {
      const {selectionStart, selectionEnd, selectionDirection} = el;
      el.value = el.value.replaceAll('\n', ' ');
      el.setSelectionRange(selectionStart, selectionEnd, selectionDirection);
    }
    if (startingAssistant) startingAssistant.text = null;
    if (resolvedAppId === 'so.tilo.assistant' && el.matches?.('textarea.w-rich-input')) void labelFirstSend();
    if (pendingQuestions.delete(el)) el.removeAttribute('aria-busy');
    if (el?.matches?.(recordEditor)) lastEditorKey = el.dataset.k;
    if (el?.tagName === 'TEXTAREA' && (el.hasAttribute?.('data-autogrow') || el.closest?.('.w-docked-foot'))) {
      autogrowTextarea(el);
    }
    if (!el?.dataset?.k) return;
    if (el === addressField()) {
      windowBar.onAddressEdit?.();
      clearAddressNotice();
      const {record, k, lvl} = el.dataset;
      const owner = windowBar.draftOwner();
      addressEdits.set(el, ev.isTrusted && doc.activeElement === el && owner
        ? {record, k, lvl, value:el.value, owner, session:client.peer.actions} : null);
    }
    const formHost = el.closest?.('form.w-modal[data-form-id], form[data-a="form_submit"][data-form-id]');
    if (formHost) {
      sendWebCmd({
        kind: 'form_edit',
        form: Number(formHost.dataset.formId),
        field: el.dataset.k,
        text: el.value,
      });
      return;
    }
    // A checkbox's click already dispatched its action. The subsequent input
    // carries the string "on", even when the person just unchecked it.
    if (el.tagName === 'INPUT' && el.type === 'checkbox' && !el.dataset.inputEvent) return;
    if (el.tagName === 'INPUT' && el.type === 'range') {
      if (el.dataset.a === 'edit' && (el.disabled || el.closest('[inert],[aria-hidden=true]'))) return;
      syncSlider(el);
      const val = el.valueAsNumber;
      if (el.dataset.a === 'slide') {
        sendWebCmd({kind:'fire', key:el.dataset.k, event:el.dataset.slide ?? 'change', value:val}, {debounceForward:true});
        return;
      }
    }
    if (el.tagName === 'TEXTAREA' && (el.classList.contains('w-code-textarea') || el.classList.contains('w-code-area'))) {
      const gutter = el.parentElement?.querySelector?.('.w-code-gutter');
      if (gutter) {
        const lines = el.value.split('\n').length;
        if (gutter.childElementCount !== lines) {
          let html = '';
          for (let i = 1; i <= lines; i++) html += `<span>${i}</span>`;
          gutter.innerHTML = html;
        }
      }
    }
    if (dateInput(ev)) return;
    const bind = el.dataset.bind || el.dataset.a;
    // A bound select also fires change, which commits the pick immediately.
    // Queuing the input too would send a second edit when change flushes it.
    if (el.tagName === 'SELECT' && bind === 'edit') return;
    if (bind === 'splice' || bind === 'edit') {
      const origin = noteBefore.get(el);
      noteBefore.delete(el);
      if (client?.peer && taskNotes(resolvedAppId, el.dataset.field) && el.matches(noteEditor)) {
        // Never show a local-only rich edit when the browser supplied no base.
        if (!origin || origin.record !== el.dataset.record || origin.field !== el.dataset.field) {
          void warnUnsaved(editorOwner());
          return;
        }
      }
      // An IME may finish with an unchanged value. The bridge emits no
      // action for it, so it must not replace a draft waiting for a receipt.
      if (origin && origin.before === el.value) return;
      let note = null;
      if (origin && client?.peer) {
        const {peer, workspace} = client;
        const sequence = textDrafts.get(el)?.sequence ?? {refused:false};
        note = {control: el, record: origin.record, field: origin.field, sequence,
          text: el.value, peer, person: peer.userPublicKey, actions:peer.actions, workspace};
        noteDraft = note;
        textDrafts.set(el, note);
        if (sequence.refused) return refuseNote(note);
      }
      sendBoundEdit(el, sendWebCmd, note, origin);
    } else if (el.dataset.inputEvent || el.dataset.ev) {
      sendWebCmd({
        kind: 'fire',
        level: el.dataset.lvl || 'root',
        key: el.dataset.k,
        event: el.dataset.inputEvent || el.dataset.ev,
        value: el.value,
      }, {debounceForward: true});
    }
  });

  surface.addEventListener('change', ev => {
    if (dateInput(ev)) return;
    const el = ev.target;
    if (!el?.dataset?.k || el.tagName !== 'SELECT') return;
    sendWebCmd({
      kind: 'edit',
      level: el.dataset.lvl || 'root',
      key: el.dataset.k,
      text: el.value,
      mode: 'edit',
    });
  });

  // Deliver a pending query before the browser or the arrow handler picks
  // a suggestion. Waiting for focusout can remove the destination mid-Tab.
  surface.addEventListener('keydown', ev => {
    if (ev.isComposing || ev.keyCode === 229 || ev.defaultPrevented) return;
    if ((ev.key === 'Tab' || ev.key === 'ArrowDown' || ev.key === 'ArrowUp') &&
        ev.target?.matches?.('.w-autocomplete > input[role=combobox][data-input-event]')) {
      flushPendingEditPressed();
    }
  }, true);

  surface.addEventListener('focusout', ({target, relatedTarget, isTrusted}) => {
    if (revealed && !revealed.parentElement?.contains(relatedTarget)) maskSecret();
    if (isTrusted && dateEdit?.el === target && doc.activeElement !== target) {
      const edit = dateEdit;
      dateEdit = null;
      finishDate(edit);
    }
    rememberParagraph(target);
    flushPendingEditPressed();
    target = boundEditor(target);
    const next = deferredProse.get(target);
    deferredProse.delete(target);
    if (!noteDraft && next && surface.contains(target)) {
      morphChildren(target.parentElement, next, null, false);
      autogrowTextarea(target);
    }
    if (!noteDraft && deferredParagraphs.has(target)) target.value = deferredParagraphs.get(target);
    deferredParagraphs.delete(target);
  });

  // Tab can land below a pinned heading. The browser still considers
  // the whole control visible, so account for the heading ourselves.
  surface.addEventListener('focusin', ({target}) => {
    const toolbar = messageToolbar(target);
    if (toolbar) messageStop(toolbar);
    if (paragraphSelection && !target.closest?.('.w-toolbar')) paragraphSelection = null;
    if (target.matches?.('.w-list-group :is(.w-open-item, .w-row-check):focus-visible')) revealOverviewRow(target);
  });
  surface.addEventListener('keydown', ev => {
    // The IME owns Enter and Escape while a candidate is being chosen.
    // Some browsers finish composition before dispatching the final keydown.
    if (ev.isComposing || ev.keyCode === 229 || ev.defaultPrevented) return;
    if ((ev.key === 'ContextMenu' || (ev.key === 'F10' && ev.shiftKey)) &&
        ev.target.matches('.w-layer[data-ctx-menu] > .w-magnify > button')) {
      ev.preventDefault();
      ctxMenuAnchor = null;
      if (!ev.repeat) sendWebCmd({kind:'menu_open', key:ev.target.closest('.w-layer').dataset.ctxMenu});
      return;
    }
    const actions = messageToolbar(ev.target);
    if (actions) {
      navigateStrip(ev, actions, actionButtons, actions.matches(':popover-open'));
      if (ev.defaultPrevented) return;
    }
    // Web search only supports plain Enter. A focused option is a button,
    // so cancel its native click as well as the field’s accept event.
    if (resolvedAppId === 'so.tilo.shell' && ev.key === 'Enter' &&
        (ev.altKey || ev.ctrlKey || ev.shiftKey || ev.metaKey) &&
        ev.target?.closest?.('.w-autocomplete')) {
      ev.preventDefault();
      return;
    }
    if (ev.key === 'Escape' && revealed) {
      maskSecret();
      ev.preventDefault();
      ev.stopPropagation();
      return;
    }
    if (ev.target.matches?.('.has-agenda > .w-month-date, .w-mini-day')) moveMonthFocus(ev);
    if (ev.defaultPrevented) return;
    treeKey(ev);
    if (ev.defaultPrevented) return;
    if (ev.target.matches?.('.w-seg-group > button.w-seg')) {
      const group = ev.target.parentElement;
      const vertical = group.matches('[role="radiogroup"]') && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown');
      navigateStrip(ev, group, ':scope > button.w-seg', vertical, true);
      if (ev.defaultPrevented) return;
    }
    const group = ev.target.closest?.('details.w-menu-group');
    if (group && (ev.key === 'ArrowRight' || (group.open && (ev.key === 'ArrowLeft' || ev.key === 'Escape')))) {
      ev.preventDefault();
      ev.stopPropagation();
      group.open = ev.key === 'ArrowRight';
      group.querySelector(group.open ? 'button:enabled' : 'summary')?.focus();
      return;
    }
    if (ev.key === 'Escape') {
      // A dialog can appear or close between app paints.
      const panel = visibleModal();
      const openOverflow = (panel ?? surface).querySelector('details.w-overflow-menu[open]');
      const nested = openOverflow?.querySelector('.w-menu-wrap.open > button');
      if (nested) {
        ev.preventDefault();
        sendWebCmd({kind:'menu_close'});
        nested.focus();
        return;
      }
      if (openOverflow) {
        ev.preventDefault();
        openOverflow.open = false;
        openOverflow.querySelector('summary')?.focus();
        return;
      }
      if (panel && !panel.querySelector('.w-menu-wrap.open, .w-menu-popup[data-menu-for]')
          && dismissModalBackdrop(panel.parentElement)) {
        ev.stopPropagation();
        ev.preventDefault();
        return;
      }

    }
    if (ev.key === 'Escape' && surface.querySelector('.w-menu-wrap.open, .w-menu-popup[data-menu-for]')) {
      ev.preventDefault();
      const anchor = menuAnchors.get(ev.target.closest('.w-menu-popup'));
      const trigger = railMenu?.menu.parentElement.querySelector('button[data-a=menu_toggle]')
        ?? ev.target.closest('.w-docked-foot .w-menu-wrap.open')?.querySelector(':scope > button[data-a=menu_toggle]')
        ?? anchor?.shortcut ?? anchor?.trigger
        ?? surface.querySelector('.w-toolbar > button[data-menu-toggle][aria-expanded=true]');
      ctxMenuAnchor = null;
      sendWebCmd({kind: 'menu_close'});
      trigger?.focus({preventScroll:true});
      return;
    }
    // Cancel the focused draft before dismissing a drawer. Menus, dialogs,
    // autocomplete and Browser's pending navigation own their own Escape.
    if (ev.key === 'Escape' && ev.target.matches(':is(input,textarea)[data-k][data-a="edit"]:is([data-field-cancel],[data-entry-cancel])') &&
        ev.target !== addressField() && !ev.target.closest('form[data-form-id], .w-autocomplete')) {
      const field = ev.target;
      if (!ev.isTrusted || field !== doc.activeElement || field.matches(':disabled,[readonly]') ||
          field.closest('[inert],[aria-hidden=true]') || surface.querySelector('.w-modal-backdrop')) return;
      ev.preventDefault();
      ev.stopPropagation();
      if (ev.repeat) return;
      const prior = fieldOrigins.get(field);
      const result = sendWebCmd({kind:'fire', level:field.dataset.lvl || 'root',
        key:field.dataset.k, event:'cancel', value:field.matches('.w-rich-input') ? field.value : undefined});
      if (!result?.ok) return;
      if (field.hasAttribute('data-entry-cancel') && !field.value && field === doc.activeElement) field.blur();
      if (prior && !field.isConnected && doc.activeElement === doc.body && surface.contains(prior.region)) {
        const trigger = [...prior.region.querySelectorAll('button[data-k]:enabled')]
          .find(button => openerKey(button) === prior.origin);
        // Touch and narrow panes put the action in a closed sheet.
        // Return to the same message's visible menu in that case.
        const target = trigger && !trigger.getClientRects().length && prior.region.matches('.w-msg')
          ? prior.region.querySelector(':scope > .w-msg-head > .w-msg-more, :scope > .w-msg-more')
          : trigger;
        target?.focus({preventScroll:true});
      }
      return;
    }
    if (ev.key === 'Escape' && drawer) {
      ev.preventDefault();
      closeDrawer();
      return;
    }
    if (ev.key === 'Escape' && !ev.defaultPrevented && !ev.target.closest('input, textarea, select, [contenteditable], [role="dialog"]')) {
      const back = ev.target.closest('.w-nav-main')?.querySelector(':scope > .w-nav-head :is(.w-list-back,.w-detail-back)');
      if (back?.getClientRects().length) {
        ev.preventDefault();
        back.click();
        return;
      }
    }
    moveChoice(ev);
    if (ev.defaultPrevented) return;
    const inMenu = ev.target.matches('button, summary') ? ev.target.closest('.w-menu-popup') : null;
    const typing = inMenu && ev.target.matches('.w-menu-item') && !ev.altKey && !ev.ctrlKey &&
      !ev.metaKey && ev.key.length === 1 && ev.key.trim() !== '';
    if (typing || (inMenu && (ev.key === 'Home' || ev.key === 'End')) ||
        ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
      // A toolbar action can open a submenu while retaining focus in More.
      // Enter that submenu before navigating the surrounding overflow list.
      const child = ev.target.matches('button[data-a=menu_toggle]')
        ? ev.target.parentElement.querySelector(':scope.open > .w-menu-popup') : null;
      const menu = child ?? inMenu
        ?? surface.querySelector('.w-menu-wrap.open > .w-menu-popup, .w-menu-popup[data-menu-for]')
        ?? surface.querySelector('details.w-overflow-menu[open] > .w-menu-popup');
      const items = menu ? [...menu.querySelectorAll('button:enabled, .w-menu-group > summary')]
        .filter(item => !item.matches('details.w-menu-group:not([open]) button, [aria-disabled=true]') &&
          !item.closest('[hidden], [inert]') && item.closest('.w-menu-popup') === menu) : [];
      if (items.length > 0) {
        ev.preventDefault();
        const idx = items.indexOf(doc.activeElement);
        if (typing) {
          // Typing in a command menu must never run the app's single-key actions.
          ev.stopPropagation();
          const next = typedChoice(ev, menu, items, idx);
          if (next) {
            next.focus({preventScroll:true});
            next.scrollIntoView({block:'nearest', inline:'nearest', behavior:'instant', container:'nearest'});
          }
          return;
        }
        choicePrefixes.delete(menu);
        const nextIdx = ev.key === 'Home' ? 0 : ev.key === 'End' ? items.length - 1
          : ev.key === 'ArrowDown' ? (idx + 1) % items.length
          : (idx <= 0 ? items.length - 1 : idx - 1);
        items[nextIdx]?.focus();
        return;
      }
    }
    cardGridKey(ev);
    if (ev.defaultPrevented) return;
    overviewKey(ev);
    if (ev.defaultPrevented) return;
    if (ev.key === 'Enter' && !ev.isComposing
        && ev.target?.matches?.('.w-autocomplete > input[role=combobox][data-input-event]')) {
      ev.preventDefault();
      if (ev.repeat) return;
      flushPendingEditPressed();
      const selected = completionList(ev.target.parentElement)?.querySelector(':scope > .w-ac-item.selected:not(:disabled)');
      sendWebCmd({
        kind: 'fire', key: ev.target.dataset.k, event: 'accept',
        value: (visibleCompletion(selected) ? selected.dataset.val : undefined) ?? ev.target.value,
      });
      return;
    }
    if ((ev.key === 'ArrowDown' || ev.key === 'ArrowUp') && ev.target?.closest?.('.w-autocomplete')) {
      const list = completionList(ev.target.closest('.w-autocomplete'));
      if (!list) return;
      const opts = [...list.querySelectorAll(':scope > .w-ac-item:not(:disabled)')].filter(visibleCompletion);
      if (opts.length > 0) {
        ev.preventDefault();
        const idx = opts.indexOf(doc.activeElement);
        const nextIdx = ev.key === 'ArrowDown'
          ? (idx + 1) % opts.length
          : (idx <= 0 ? opts.length - 1 : idx - 1);
        opts[nextIdx]?.focus();
        return;
      }
    }
    if (ev.key === 'Escape' && ev.target === addressField() && addressEdits.has(ev.target)) {
      if (!ev.isTrusted || ev.isComposing || ev.keyCode === 229 || ev.repeat) return;
      ev.preventDefault();
      flushPendingEditPressed();
      const field = ev.target, edit = addressEdits.get(field);
      if (field !== doc.activeElement || field.readOnly || !currentAddressEdit(field, edit)) return;
      const result = sendWebCmd({kind:'fire', level:edit.lvl || 'root', key:edit.k, event:'cancel'},
        {cancelledAddress:field});
      if (result?.ok && addressEdits.get(field) === edit) {
        addressEdits.delete(field);
        clearAddressNotice();
      }
      return;
    }
    if (ev.key === 'Escape' && ev.target?.dataset?.acCancel === 'true') {
      ev.preventDefault();
      sendWebCmd({
        kind: 'fire',
        level: ev.target.dataset.lvl || 'root',
        key: ev.target.dataset.k,
        event: 'cancel',
      });
      return;
    }
    if (ev.key === 'Enter' && ev.target.matches?.('textarea[data-single-line]')) {
      ev.preventDefault();
      if (!ev.repeat) finishTitle(ev.target);
      return;
    }
    const submitsOnEnter = ev.target?.dataset?.submit === '1' || ev.target?.dataset?.submit === 'true';
    if (ev.key === 'Enter' && !ev.isComposing && submitsOnEnter && (!ev.shiftKey || ev.ctrlKey || ev.metaKey)) {
      ev.preventDefault();
      if (ev.repeat) return;
      flushPendingEditPressed();
      const field = ev.target;
      if (field === addressField()) {
        // An app can still receive plain text without permission to open a
        // site. A synthetic key must never discard an existing document.
        if (!ev.isTrusted && frameAddress()) return;
        // Keep typing available through a recheck. Never replay a key on
        // completion. The next deliberate Return can use the same draft.
        if (!windowBar.selected() || !engine || handle == null) {
          if (ev.isTrusted && field === doc.activeElement) {
            clearAddressNotice();
            addressNotice = onToast(windowBar.addressWait());
          }
          return;
        }
        clearAddressNotice();
      }
      if (ev.isTrusted && addressEdits.has(field)) {
        const edit = addressEdits.get(field);
        // A replaced draft must not fall through as a new explicit URL.
        if (field !== doc.activeElement || !currentAddressEdit(field, edit)) return;
        // Reject malformed HTTP addresses before Browser commits a new
        // starting address. Browser treats words separated by spaces as
        // search or extension input. Keep those on its normal submit path.
        const typed = edit.value.trim();
        if (/^https?:\/\//i.test(typed) && !typed.includes(' ') && !URL.canParse(typed)) {
          field.setAttribute('aria-invalid', 'true');
          invalidAddress = field;
          addressNotice = onToast(windowBar.invalidAddress?.() ?? 'Check the web address and try again.');
          return;
        }
        addressEdits.delete(field);
        const address = browserSiteAddress(edit.value);
        if (address) return editAndSubmitAddress(field, address);
      }
      void activate(ev.target, {
        kind: 'fire',
        level: ev.target.dataset.lvl || 'root',
        key: ev.target.dataset.k,
        event: 'submit',
        value: ev.target.value,
      }, {submitted: isBrowser() && ev.isTrusted && ev.target === doc.activeElement && ev.target.tagName === 'INPUT'
        ? ev.target.value.trim() : null});
    }
  });

  // Keyboard accessibility: Tab focus trap in modals, Tab indent in code editors, Enter/Space on custom interactive rows
  surface.addEventListener('keydown', ev => {
    if (ev.key === 'Tab') {
      if (modal && (ev.defaultPrevented || ev.isComposing || ev.keyCode === 229 || modalTab(ev))) return;
      const sidebar = !modal && drawer?.shell.querySelector(drawer.query);
      if (sidebar) {
        const focusables = [...sidebar.querySelectorAll(focusable)].filter(el => el.getClientRects().length);
        if (focusables.length > 0) {
          const first = focusables[0];
          const last = focusables[focusables.length - 1];
          if (ev.shiftKey && (doc.activeElement === first || !focusables.includes(doc.activeElement))) {
            ev.preventDefault();
            last.focus();
            return;
          }
          if (!ev.shiftKey && doc.activeElement === last) {
            ev.preventDefault();
            first.focus();
            return;
          }
        }
      }
      if (ev.target?.tagName === 'TEXTAREA' && (ev.target.classList.contains('w-code-textarea') || ev.target.classList.contains('w-code-area'))) {
        ev.preventDefault();
        const ta = ev.target;
        const start = ta.selectionStart ?? 0;
        const end = ta.selectionEnd ?? start;
        ta.value = `${ta.value.slice(0, start)}  ${ta.value.slice(end)}`;
        ta.selectionStart = ta.selectionEnd = start + 2;
        ta.dispatchEvent(new Event('input', {bubbles: true}));
        return;
      }
    }
    if (!ev.defaultPrevented && (ev.key === 'Enter' || ev.key === ' ')) {
      // A nested button, link or editor owns its native keyboard action.
      const target = ev.target?.closest?.('[data-ev][data-k]');
      if (target && !ev.target.closest('button,input,textarea,a,select,summary,[contenteditable]')) {
        ev.preventDefault();
        target.click();
      }
    }
  });

  // A file transfer is itself a user gesture, even after the last click's
  // transient activation expires. Bind it to the visible draft under the
  // pointer (or caret) and let its file.choose capture the destination.
  {
    const draftSelector = 'textarea.w-rich-input[data-submit]:enabled:read-write';
    function attachmentTarget(ev) {
      if (resolvedAppId !== 'so.tilo.assistant' && resolvedAppId !== 'so.tilo.chat') return;
      if (!ev.isTrusted || ev.defaultPrevented || disposed || !client?.uploadFile ||
          !engine?.mod.web_gesture || handle == null) return;
      if (ev.target.closest?.('[inert],[hidden],.w-popover-body,[data-panel-layer]') ||
          surface.querySelector('.w-modal-backdrop')) return;
      const region = ev.target.closest?.('.w-docked-foot,.w-docked');
      let foot = region;
      if (region?.matches('.w-docked')) {
        // Only the conversation under the pointer can offer its draft.
        // A split document, nested editor or sidebar keeps its own drops.
        if (ev.type === 'paste' || ev.target.closest('input,textarea,[contenteditable],.w-drop-target')) return;
        foot = region.querySelector(':scope > .w-docked-foot');
        if (!region.hasAttribute('data-centre') &&
            !foot?.matches(':is(.w-conversation,.w-docked-content):has([data-follow-end]) + .w-docked-foot')) return;
      }
      if (!foot || foot.closest('[inert],[hidden]')) return;
      const fields = foot.querySelectorAll(draftSelector);
      if (fields.length !== 1 || !fields[0].getClientRects().length) return;
      if (ev.type === 'paste' && (ev.target !== fields[0] || doc.activeElement !== ev.target)) return;
      const buttons = foot.querySelectorAll('button[data-icon="paperclip"][data-a="fire"][data-ev="press"][data-k]:enabled:not([aria-disabled=true])');
      if (buttons.length === 1 && buttons[0].getClientRects().length) return buttons[0];
    }
    function receiveFiles(ev) {
      const transfer = ev.clipboardData ?? ev.dataTransfer;
      if (!transfer?.files.length) return;
      const control = attachmentTarget(ev);
      if (!control) return;
      ev.preventDefault();
      if (ev.type === 'drop' && (control !== offered || control.dataset.record !== record)) return;
      if (picking) return onToast('Finish the current upload first.');
      const result = JSON.parse(engine.mod.web_gesture(handle, JSON.stringify({
        kind:'fire', event:'press', key:control.dataset.k, level:control.dataset.lvl || 'root',
      })));
      if (!result.ok || !result.picker) return onToast(result.message || 'Could not attach files.');
      void chooseFiles(result.picker, control, [...transfer.files]);
    }
    surface.addEventListener('paste', receiveFiles);
    let highlighted, offered, record, expiry;
    function highlight(control) {
      // A cancelled external drag can stop sending dragover without a
      // final dragleave. Expire only this pane's transient feedback.
      clearTimeout(expiry);
      if (control) expiry = setTimeout(() => highlight(null), 1200);
      offered = control;
      record = control?.dataset.record;
      const box = control?.closest('.w-docked-foot');
      if (highlighted === box && (!box || box.hasAttribute('data-file-drop'))) return;
      highlighted?.removeAttribute('data-file-drop');
      highlighted = box;
      box?.setAttribute('data-file-drop', '');
    }
    surface.addEventListener('dragover', ev => {
      if (!ev.dataTransfer?.types.includes('Files')) return;
      const control = attachmentTarget(ev);
      if (!control) return highlight(null);
      ev.preventDefault();
      ev.dataTransfer.dropEffect = picking ? 'none' : 'copy';
      highlight(picking ? null : control);
    });
    surface.addEventListener('dragleave', ev => {
      const pane = highlighted?.closest('.w-docked') ?? highlighted;
      if (!pane?.contains(ev.relatedTarget)) highlight(null);
    });
    surface.addEventListener('drop', ev => {
      try { receiveFiles(ev); } finally { highlight(null); }
    });
  }

  // Drag-and-drop file upload bridge for `apps/tl/files`
  const isFilesApp = () => appDir === 'apps/tl/files' || resolvedAppId === 'so.tilo.file-explorer';
  host.addEventListener('dragover', ev => {
    if (!isFilesApp() || !ev.dataTransfer?.types?.includes('Files')) return;
    ev.preventDefault();
    ev.dataTransfer.dropEffect = 'copy';
    host.dataset.dropActive = 'true';
  });
  host.addEventListener('dragleave', ev => {
    if (!host.contains(ev.relatedTarget)) delete host.dataset.dropActive;
  });
  host.addEventListener('drop', async ev => {
    delete host.dataset.dropActive;
    if (!isFilesApp() || !client?.uploadFile) return;
    const files = [...(ev.dataTransfer?.files ?? [])];
    if (files.length === 0) return;
    ev.preventDefault();
    for (const file of files) {
      try {
        onToast(`Uploading ${file.name}…`);
        const content = await client.uploadFile(file);
        await client.invoke('so.tilo.file-explorer', 'upload', {
          name: file.name,
          content,
          size: file.size,
          mime: file.type || 'application/octet-stream',
        });
        onToast(`Uploaded ${file.name}`);
      } catch (err) {
        onToast(`Upload ${file.name}: ${err?.message ?? err}`);
      }
    }
    scheduleHydrate(100);
  });

  function selectSectionNow(rawSection) {
    const pane = resolveSettingsPane(rawSection);
    if (!pane || !engine || handle == null || disposed) return false;
    const expectedLabel = (SETTINGS_PANE_LABELS[pane] || pane.replace(/_/g, ' ')).toLowerCase();
    const items = [...surface.querySelectorAll('.w-nav-item[data-k]')];
    const match = items.find(btn => btn.dataset.navKey === pane) ?? items.find(btn => {
      const k = String(btn.dataset.k || '').toLowerCase();
      if (k === pane || k.endsWith(`/${pane}`) || k.endsWith(`:${pane}`) || k.includes(`"${pane}"`)) return true;
      const lbl = (btn.querySelector('.w-nav-item-label')?.textContent || btn.textContent || '').trim().toLowerCase();
      return lbl === expectedLabel;
    });
    if (!match) return false;
    // The command synchronously renders another page with the same sidebar.
    // Consume its destination before that render can select it again.
    pendingSection = '';
    sendWebCmd({kind: 'fire', level: match.dataset.lvl || 'root', key: match.dataset.k, event: match.dataset.ev || 'select'});
    return true;
  }

  async function open() {
    openingRecipient = () => false;
    try {
      // Reuse only the renderer's empty, pre-hydration layout from this
      // window group. Focus the actual field inside the opening gesture.
      // The new handle binds to that same node, without replaying input.
      const openingFocus = doc.activeElement;
      if (windowBar?.blank && isBrowser() && windowBar.selected()) {
        styleEl.textContent = appStyles(windowBar.blank.css);
        host.append(styleEl, surface);
        applyWebBody(windowBar.blank.body);
        addressField()?.focus({preventScroll:true});
      }
      engine = await loadTilolangEngine();
      if (disposed) return;
      const slug = appDir.replace(/^apps\/tl\//, '').replace(/\/.*$/, '');
      const wantsExtraEmbeds = !documentView && (slug === 'assistant' || slug === 'chat');
      if (typeof engine.ensureAppFiles === 'function') {
        await engine.ensureAppFiles(appDir);
        if (wantsExtraEmbeds) {
          await Promise.all(
            EXTRA_EMBED_PACKAGES.map(pkg => engine.ensureAppFiles(`apps/tl/${pkg}`).catch(() => {})),
          );
        }
      }
      if (disposed) return;
      if (handle != null) {
        disposeDrops?.();
        disposeDrops = null;
        try { engine.mod.web_close_app(handle); } catch {}
        handle = null;
      }
      const rect = host.getBoundingClientRect();
      const width = Math.max(44, Math.round(rect.width || 1024));
      const height = Math.max(44, Math.round(rect.height || 720));
      // Open empty (`scenario: ""`) — real state comes from the live workspace via `web_hydrate`
      const opts = {width, height, dark: isDark, scenario: ''};
      // The page defaults to the desktop. An app pane opens Shell's settings
      // and knows the package directory before it learns the app ID.
      if (appDir === 'apps/tl/shell') opts.root = webRail ? 'layout' : 'shell';
      if (locale) opts.locale = locale;
      const recipient = pressOpening(client);
      const viewerId = client?.peer?.userPublicKey || '';
      if (viewerId) {
        if (!documentView && client.workspace) opts.dragWorkspace = client.workspace;
        opts.viewerId = viewerId;
        opts.viewerName = client?.member?.label || 'You';
      }
      if (wantsExtraEmbeds) {
        opts.extraPackages = [...EXTRA_EMBED_PACKAGES];
      }
      const openPage = () => JSON.parse(
        engine.mod.web_open_app(engine.filesCached ? '' : engine.filesJson, appDir, JSON.stringify(opts)),
      );
      let opened = openPage();
      // A cached module may predate pane transfers or extra packages. Only
      // share drag state if the module accepted the workspace scope.
      for (const key of ['dragWorkspace', 'extraPackages']) {
        if (!opened.ok && opts[key] && new RegExp('unknown field .?' + key, 'i').test(opened.message)) {
          delete opts[key];
          opened = openPage();
        }
      }
      dragPane = opts.dragWorkspace ? {client,workspace:opts.dragWorkspace,viewer:viewerId} : null;
      if (disposed) {
        if (opened.ok && opened.handle != null) engine.mod.web_close_app(opened.handle);
        return;
      }
      if (!opened.ok) {
        renderError(`${appLabel || appDir} didn’t open`, opened.message || 'The app could not start.');
        return;
      }
      handle = opened.handle;
      openingRecipient = recipient;
      reportedPresses = pressReports();
      latestCalculation = undefined;
      resolvedAppId = opened.app?.app || resolvedAppId || appDir;
      if (documentView && opened.app?.app !== appId) {
        documentView.failed();
        return;
      }
      watchedApps = new Set([resolvedAppId]);
      for (const pkg of documentView ? [] : (opened.packages ?? [])) {
        if (pkg?.app) watchedApps.add(pkg.app);
      }
      if (wantsExtraEmbeds) {
        for (const pkg of EXTRA_EMBED_PACKAGES) {
          const extraId = EXTRA_EMBED_APP_IDS[pkg];
          if (extraId) watchedApps.add(extraId);
        }
      }
      host.dataset.tlApp = resolvedAppId;
      onAppId(resolvedAppId);

      styleEl.textContent = appStyles(opened.css || '');
      if (surface.parentNode !== host) host.replaceChildren(styleEl, surface);
      if (resolvedAppId === 'so.tilo.assistant' && !documentView && client) {
        replyModels = followReplyModels(client, engine.mod, handle, applyWebBody);
        replyModels?.setVisible(host.style.display !== 'none');
      }
      // A rail is only wide enough for the web style. Never paint the
      // desktop window strip while waiting for workspace readings.
      if (!webRail || !setReading('tilo.styles', {current:'so.tilo.shell:web', offered:[]})) {
        applyWebBody(opened.body || '');
      }
      if (windowBar && isBrowser()) {
        const field = addressField();
        if (windowBar.focusAddress && windowBar.selected() && doc.activeElement === openingFocus) {
          field?.focus({preventScroll:true});
        }
        const empty = field?.value === '' && !surface.querySelector('iframe, [src], textarea') &&
          !opened.body.includes('<iframe');
        windowBar.onAddressReady(empty ? {body:opened.body, css:opened.css || ''} : null);
      }

      // Restore window state before the first editable frame. The workspace
      // readings may take longer and can select a different composer.
      if (onFirstView) {
        await onFirstView();
        if (disposed) return;
      }

      // Hydrate immediately with live workspace CRDT documents (app + all `use`d deps)
      await hydrateFromWorkspace();
      if (disposed) return;
      if (documentView?.record) {
        // Opening a supplied record is a view transition. Never forward
        // side effects, or silently display a different record on refusal.
        const result = JSON.parse(engine.mod.web_act(handle,
          JSON.stringify({kind: 'open', open: documentView.record})));
        const detail = JSON.parse(engine.mod.web_active_document(handle))?.document;
        if (!documentReady || !result.ok || result.pressed?.length || typeof result.body !== 'string' ||
            detail?.app !== appId || detail?.record !== documentView.record) {
          documentView.failed();
          return;
        }
        applyWebBody(result.body);
      }
      if (!documentView && client?.workspace && client.read && engine.mod.web_invocation_reads && engine.mod.web_set_invocations) {
        activity = followInvocations(doc, client, engine.mod, handle, applyWebBody);
      }
      if (resolvedAppId === 'so.tilo.activity' && client?.workspace && engine.mod.web_history_page) {
        historyFeed = followHistory(client, engine.mod, handle, applyWebBody);
        historyFeed.refresh();
      }
      initialized = true;
      reportDocument();

      // Re-hydrate live whenever the Agent, another member, or workspace governance/access changes
      if (client && !unsubChanges) {
        unsubChanges = client.onChanges(changed => {
          activity?.changed(changed);
          historyFeed?.changed(changed);
          const hit = changed.some(c => isHydrationRelevantApp(c?.app, watchedApps));
          if (changed.some(c => isHydrationRelevantApp(c?.app, null))) replyModels?.clear();
          if (hit) scheduleHydrate(80);
        });
      }
      if (client && !unsubDurable && typeof client.onDurable === 'function') {
        unsubDurable = client.onDurable(ev => {
          activity?.changed([ev?.record]);
          historyFeed?.changed([ev?.record]);
          const app = ev?.record?.app;
          if (!app || isHydrationRelevantApp(app, null)) replyModels?.clear();
          if (!app || isHydrationRelevantApp(app, watchedApps)) scheduleHydrate(80);
        });
      }

      if (typeof ResizeObserver === 'function' && !resizeObserver) {
        resizeObserver = new ResizeObserver(() => {
          clearTimeout(resizeTimer);
          resizeTimer = setTimeout(() => {
            if (!engine || handle == null || disposed) return;
            const r = host.getBoundingClientRect();
            if (!r.width || !r.height) return;
            const w = Math.max(44, Math.round(r.width));
            const h = Math.max(44, Math.round(r.height));
            try {
              const res = JSON.parse(engine.mod.web_resize(handle, w, h));
              if (res.ok && typeof res.body === 'string') {
                applyResize(res.body);
                flights?.resized();
              }
            } catch {}
          }, 80);
        });
        resizeObserver.observe(host);
      }
      if (typeof onReady === 'function') {
        await onReady({engine, handle, setReading, selectSection: selectSectionNow});
      }
      if (pendingSection) {
        selectSectionNow(pendingSection);
      }
    } catch (err) {
      if (disposed) return;
      console.error(`tilolang-web open ${appDir} failed:`, err);
      renderError(`${appLabel || appDir} didn’t load`, String(err?.message ?? err));
    }
  }

  function setReading(resource, value) {
    if (!engine || handle == null || disposed) return false;
    // Search and Apps replace the strip before focusin can dismiss its
    // menu. Clear the engine's open key while the trigger still exists.
    if (railMenu && resource === 'desktop:overlays' && value?.here !== 'none') {
      sendWebCmd({kind:'menu_close'});
    }
    const windows = resource === 'session:windows' && windowSource && resolvedAppId === 'so.tilo.shell';
    if (windows) sources.clear();
    if (typeof engine.mod.web_set_reading !== 'function') return false;
    try {
      const json = typeof value === 'string' ? value : JSON.stringify(value);
      const res = JSON.parse(engine.mod.web_set_reading(handle, resource, json));
      if (!res?.ok) return false;
      if (windows) {
        const rows = JSON.parse(json)?.all;
        for (const row of Array.isArray(rows) ? rows : []) {
          if (!row?.key || row.preview !== 'live' || row.elsewhere !== false ||
              !row.workspace_key || row.workspace_key !== client?.workspace) continue;
          const source = windowSource(row.key);
          if (source) sources.set(row.key, {workspace: row.workspace_key, source});
        }
      }
      if (typeof res.body === 'string' && res.body.length > 0) {
        applyWebBody(res.body);
      }
      return true;
    } catch (err) {
      if (windows) sources.clear();
      console.error(`tilolang-web set_reading ${resource} failed:`, err);
      return false;
    } finally {
      // Permission can change even if the shell rendered identical HTML.
      if (windows) pictures?.refresh();
    }
  }

  void open();

  return {
    host,
    surface,
    setReading,
    questionDraft(control) {
      const field = questionField(control);
      if (!field || (!control && !field.value)) return null;
      return {record:field.dataset.record, key:field.dataset.k, text:field.value};
    },
    restoreQuestion({record, key, text}) {
      const field = questionField();
      if (!field || field.dataset.record !== record || field.dataset.k !== key) return false;
      if (field.value || typeof text !== 'string' || !text) return true;
      field.value = text;
      field.dispatchEvent(new doc.defaultView.Event('input', {bubbles:true}));
      return true;
    },
    addressReady: () => Boolean(addressField()),
    focusAddress: () => addressField()?.focus({preventScroll:true}),
    canRepeatAddress: value => !disposed && addressField()?.readOnly === false && frameAddress() === value,
    emptyAddress: () => !addressField()?.readOnly && handle != null && addressField()?.value === '' && !frameAddress(),
    submitAddress,
    selectSection(section) {
      pendingSection = String(section || '').trim();
      return selectSectionNow(pendingSection);
    },
    getActiveThreadId() {
      const sel = surface.querySelector('.w-nav-item.selected[data-k], .w-list-row.selected[data-k], [data-active-thread], [data-conversation-id]');
      if (!sel) return '';
      return String(sel.dataset?.activeThread || sel.dataset?.conversationId || sel.dataset?.k || '');
    },
    refresh() { void hydrateFromWorkspace(); },
    setVisible(visible) {
      if (!visible && dateEdit) {
        finishDate(dateEdit, true);
        dateEdit = null;
      }
      if (!visible) {
        visibilityEpoch += 1;
        actionHints?.close();
        clearAddressNotice();
      }
      host.style.display = visible ? 'flex' : 'none';
      if (lastRenderedHtml.includes('w-autocomplete')) syncCompletions(surface);
      tickLiveWidgets();
      replyModels?.setVisible(visible);
      if (visible && engine && handle != null && !disposed) {
        const r = host.getBoundingClientRect();
        if (r.width > 0 && r.height > 0) {
          const w = Math.max(44, Math.round(r.width));
          const h = Math.max(44, Math.round(r.height));
          try {
            const res = JSON.parse(engine.mod.web_resize(handle, w, h));
            if (res.ok && typeof res.body === 'string') {
              applyResize(res.body);
            }
          } catch {}
        }
      }
    },
    setLocale(next) {
      noticeGeneration += 1;
      locale = next;
      firstSendMessages = null;
      modelComputers = null;
      if (disposed || !engine || handle == null || !engine.mod.web_set_locale) return;
      const res = JSON.parse(engine.mod.web_set_locale(handle, locale));
      if (res.ok && typeof res.body === 'string') applyWebBody(res.body);
    },
    setTheme(nextDark) {
      isDark = Boolean(nextDark);
      if (!engine || handle == null || disposed) return false;
      if (typeof engine.mod.web_set_theme !== 'function') return false;
      try {
        const res = JSON.parse(engine.mod.web_set_theme(handle, isDark));
        if (!res?.ok) return false;
        if (typeof res.css === 'string') styleEl.textContent = appStyles(res.css);
        return true;
      } catch {
        return false;
      }
    },
    hasUnconfirmedEdits,
    dispose() {
      disposed = true;
      closeModelPopup(modelPopup?.id);
      if (guardingEdits) updateLeaveWarning();
      switches.dispose();
      maskSecret();
      sendFailure?.close?.();
      clearAddressNotice();
      actionHints?.close();
      copies.dispose();
      replyModels?.dispose();
      activity?.dispose();
      historyFeed?.dispose();
      closeDrawer(false);
      pickerSwipe?.dispose();
      for (const state of following.values()) state.dispose();
      following.clear();
      for (const panel of panels.values()) panel.dispose();
      panels.clear();
      for (const anchor of menuAnchors.values()) anchor.dispose();
      menuAnchors.clear();
      emojiPicker?.close();
      flights?.dispose();
      pictures?.dispose();
      localImages?.dispose();
      sources.clear();
      dock?.dispose();
      canvases?.dispose();
      drawings?.dispose();
      panelDrag?.dispose();
      inView?.dispose();
      disposeDrops?.();
      edges?.dispose();
      runs?.dispose();
      boards?.dispose();
      swipes?.dispose();
      tools?.dispose();
      tables?.disconnect();
      paths?.disconnect();
      audio?.dispose();
      flushPendingEditPressed();
      clearTimeout(resizeTimer);
      clearTimeout(hydrateDebounceTimer);
      clearTimeout(liveWidgetTimer);
      clocks.dispose();
      doc.removeEventListener('visibilitychange', tickLiveWidgets);
      doc.removeEventListener('click', onDocClick);
      doc.defaultView.removeEventListener('blur', onWindowBlur);
      railMenu?.events.abort();
      doc.removeEventListener('keydown', onDocKeydown);
      releaseFocus?.();
      releaseComposer?.();
      resizeObserver?.disconnect();
      unsubChanges?.();
      unsubDurable?.();
      if (engine && handle != null) {
        try { engine.mod.web_close_app(handle); } catch {}
        handle = null;
      }
      host.remove();
    },
  };
}

function buildAppearanceReading(overrides = {}) {
  let savedMode = 'automatic';
  let savedAccent = null;
  try {
    const t = globalThis.localStorage?.getItem('tilo-theme');
    if (t === 'light' || t === 'dark' || t === 'automatic') savedMode = t;
    const a = globalThis.localStorage?.getItem('tilo-accent');
    if (a) savedAccent = a;
  } catch {}
  return {
    mode: overrides.mode ?? savedMode,
    dark_theme: 'tilo-dark',
    light_theme: 'tilo-light',
    high_contrast: false,
    reduce_motion: false,
    reduce_transparency: false,
    text_scale: 1.0,
    ui_scale: 1.0,
    accent: 'accent' in overrides ? overrides.accent : savedAccent,
    ui_face: null,
    wallpaper_target: 'background',
    wallpaper_scope: 'workspace',
    ...overrides,
  };
}

function roleDisplayName(role) {
  const r = String(role || 'viewer').trim().toLowerCase();
  return r ? `${r[0].toUpperCase()}${r.slice(1)}` : 'Viewer';
}

export function buildPeopleReading(client, {mayInvite = false} = {}) {
  const viewerId = String(client?.peer?.userPublicKey || '');
  const meName = client?.member?.label || 'You';
  const meColour = String(client?.member?.colour || client?.member?.color || '').replace(/^#/, '');
  const online = typeof client?.onlineMembers === 'function' ? client.onlineMembers() : [];
  const toPerson = (m, isMe = false) => ({
    key: String(m.publisher || m.user || (isMe ? (viewerId || 'self') : m.label || 'member')),
    name: String(m.label || (isMe ? meName : 'Member')),
    colour: String(m.colour || m.color || '').replace(/^#/, ''),
    photo: String(m.photo || ''),
    agent: Boolean(m.agent),
    bot: false,
    automatic: false,
    me: isMe,
    availability: String(m.availability || 'available'),
    doing: '',
    activity: String(m.activity || ''),
    in_app: '',
    call: String(m.call || ''),
    follows: '',
    joined: '',
    following: false,
    follower: false,
    can_message: !isMe,
    given: '',
    colour_id: '',
    colour_slot: null,
    devices: [],
    linked: [],
    agent_client: '',
    user_key: String(m.user || (isMe ? viewerId : '')),
  });
  return {
    rows: online.map(m => toPerson(m, Boolean(viewerId && m.user === viewerId))),
    me: toPerson({publisher: viewerId || 'self', user: viewerId, label: meName, colour: meColour, photo: client?.peer?.photo || ''}, true),
    showing: '',
    following: '',
    stopped: '',
    waved: '',
    waved_to: '',
    arrived: [],
    arrived_keys: [],
    arrived_seen: '',
    may_invite: Boolean(mayInvite),
    workspace: client?.workspaceName || 'Workspace',
  };
}

// A background read can fail after a successful write, or with no write at all.
function workspaceReadFailure(resource, error, messages) {
  const subject = resource === 'workspace/members'
    ? localized(messages, 'workspace-members-read', 'Couldn’t load workspace members.')
    : localized(messages, 'workspace-access-read', 'Couldn’t load workspace permissions.');
  const reason = String(error?.code ?? '') + ' ' + String(error?.message ?? error);
  let detail;
  if (/permission[-_ ]denied|^denied\b|forbidden|unauthorized|access denied|not permitted|may not invoke/i.test(reason)) {
    detail = localized(messages, 'workspace-read-denied', 'Ask a workspace owner to check your access.');
  } else if (/unreachable|offline|network[-_ ]error|failed to fetch|networkerror|load failed|connection refused/i.test(reason)) {
    detail = localized(messages, 'workspace-read-network', 'Couldn’t reach your Tilo host. Check your connection and try again.');
  } else {
    detail = localized(messages, 'workspace-read-help', 'Check with a workspace owner if this continues.');
  }
  return subject + ' ' + detail;
}

/**
 * Stage live workspace platform readings (`models`, workspace agents, authoritative
 * `workspace/members`, `workspace/access`, `workspace/content`, `accounts`, `session:invite`,
 * `session:people`, `session:privacy`, `settings/*`, `session:devices` via `so.tilo.devices`)
 * into a mounted `tilolang-web` handle. On an absent or refused `workspace/members` read,
 * clears any stale membership reading (`"null"`) and surfaces a recoverable user error
 * instead of keeping a stale member list.
 */
export async function hydratePlatformReadings({
  engine,
  handle,
  client,
  applyWebBody = () => {},
  onToast = () => {},
  isDisposed = () => false,
  inviteState = null,
  settingReading = () => null,
  onReadFailure = (resource, error) => onToast(workspaceReadFailure(resource, error)),
}) {
  const pushReading = (resource, value, force = false) => {
    if (isDisposed()) return;
    const payload = value && typeof value === 'object' ? JSON.stringify(value) : 'null';
    const r = JSON.parse(engine.mod.web_set_reading(handle, resource, payload));
    if (!isDisposed() && r.ok && typeof r.body === 'string') {
      applyWebBody(r.body, {force});
      return true;
    } else if (!r.ok) {
      console.warn(`tilolang-web web_set_reading ${resource} failed:`, r.message);
    }
    return false;
  };
  let models = null;
  try {
    const reading = extractReadingRecord(await client.read('tilo.models', ''));
    if (Array.isArray(reading?.providers)) models = reading;
  } catch {}
  if (!models && typeof client.hasAction === 'function') {
    try {
      if (await client.hasAction('tilo.models', 'list')) {
        const listed = unwrapActionOutput(await client.invoke('tilo.models', 'list', {}));
        if (Array.isArray(listed?.providers)) models = listed;
      }
    } catch {}
  }
  // An open assistant must also learn when its model providers are no longer available.
  pushReading('models', models);
  try {
    const agentsReading = await client.read('tilo.workspace', 'derived:tilo.workspace.agent@tab:0000000000000000');
    const val = extractReadingRecord(agentsReading);
    pushReading('workspace:tilo.workspace.agent', val);
  } catch {
    pushReading('workspace:tilo.workspace.agent', null);
  }
  // Authoritative `workspace/members`: ALWAYS throw on transport/refusal error and clear stale
  // membership to `"null"` on absent or refused reads even when `workspace:tilo.workspace.agent`
  // remains populated, surfacing a recoverable error toast.
  try {
    const membersReading = await client.read('tilo.workspace', 'workspace/members', {throwOnError: true});
    const val = extractReadingRecord(membersReading);
    pushReading('workspace/members', val);
  } catch (err) {
    pushReading('workspace/members', null);
    if (!isDisposed()) {
      console.warn(`tilolang-web workspace/members read failed:`, err);
      onReadFailure('workspace/members', err);
    }
  }

  // Authoritative `may_invite` capability from `peer.membership.mayInvite()` (fail-closed false).
  let mayInvite = false;
  try {
    if (typeof client.peer?.membership?.mayInvite === 'function') {
      mayInvite = Boolean(await client.peer.membership.mayInvite());
    }
  } catch {
    mayInvite = false;
  }

  // Authoritative `workspace/access`: ALWAYS request with `{throwOnError: true}`, invalidate any
  // stale grants / `can_administer` reading to `"null"` on absent or refused reads, and NEVER
  // fabricate governance capabilities (`can_administer`, `can_grant`, `can_transfer`, empty grants)
  // from `peer.membership.list()`. Distinguish unsupported hosts from denied/refused reads.
  try {
    const accessReading = await client.read('tilo.workspace', 'workspace/access', {throwOnError: true});
    let accessVal = extractReadingRecord(accessReading);
    if (!accessVal) {
      pushReading('workspace/access', null);
    } else {
      if (accessVal.governance && typeof client.peer?.membership?.mayInvite === 'function') {
        accessVal = {
          ...accessVal,
          governance: {
            ...accessVal.governance,
            can_invite: Boolean(accessVal.governance.can_invite) && mayInvite,
          },
        };
      }
      pushReading('workspace/access', accessVal);
    }
  } catch (err) {
    pushReading('workspace/access', null);
    const code = String(err?.code || '').toLowerCase();
    const msg = String(err?.message || err || '');
    const unsupportedHost =
      code === 'unknown-action' ||
      code === 'not-offered' ||
      code === 'unsupported' ||
      /\b(not offered|unknown resource|unsupported)\b/i.test(msg);
    if (!isDisposed() && !unsupportedHost) {
      console.warn('tilolang-web workspace/access read failed:', err);
      onReadFailure('workspace/access', err);
    }
  }

  // `workspace/content`
  try {
    const contentVal = extractReadingRecord(await client.read('tilo.workspace', 'workspace/content'))
      ?? {file_bytes: 0, member_bytes: 0, hourly_bytes: 0, refusals: []};
    pushReading('workspace/content', contentVal);
  } catch {}

  // `accounts` (`tilo.accounts`)
  try {
    const acctReading = await client.read('tilo.accounts', '');
    let acctVal = extractReadingRecord(acctReading);
    if (!acctVal) {
      acctVal = {accounts: [], connected: [], connections: []};
    } else if (Array.isArray(acctVal)) {
      acctVal = {accounts: acctVal, connected: [], connections: []};
    } else if (!Array.isArray(acctVal.accounts)) {
      acctVal = {accounts: [], connected: [], connections: [], ...acctVal};
    }
    pushReading('accounts', acctVal);
  } catch {}

  // `session:invite`
  try {
    const inviteVal = extractReadingRecord(await client.read('so.tilo.device', 'session:invite'))
      ?? inviteState
      ?? {link: '', ticket: ''};
    pushReading('session:invite', inviteVal);
  } catch {}

  // `session:people` (personal identity kept strictly separate from workspace membership)
  try {
    const peopleVal = extractReadingRecord(await client.read('so.tilo.device', 'session:people'))
      ?? buildPeopleReading(client, {mayInvite});
    pushReading('session:people', peopleVal);
  } catch {}

  // `session:privacy`
  try {
    const privacyVal = extractReadingRecord(await client.read('so.tilo.device', 'session:privacy'))
      ?? {capabilities: [], answers: [], secrets: null, security: null};
    pushReading('session:privacy', privacyVal);
  } catch {}

  // `settings/*` sections
  try {
    async function readSection(record, fallback) {
      const receive = settingReading(record);
      let value;
      try {
        value = extractReadingRecord(await client.read('so.tilo.settings.sections', record,
          receive ? {noDedupe:true} : undefined));
      } catch (error) {
        if (!receive) throw error;
        receive(null);
        return;
      }
      const publish = force => pushReading(record, record === 'settings/appearance'
        ? buildAppearanceReading(value || {}) : value ?? fallback, force);
      if (receive) receive(value, publish);
      else publish();
    }
    await readSection('settings/appearance');
    for (const [sec, fallback] of [
      ['settings/accessibility', {}],
      ['settings/notifications', {}],
      ['settings/locale', {
        currency: 'USD',
        date_format: 'Language',
        time_format: 'Language',
        measurement: 'Metric',
        number_style: 'DecimalPoint',
        first_day_of_week: 'Monday',
      }],
      ['settings/text-assistance', {}],
      ['settings/shortcuts-table', {}],
      ['settings/identity', {}],
      ['settings/agent-models', {}],
    ]) {
      await readSection(sec, fallback);
    }
  } catch {}

  // The engine names this device section with a placeholder. Only the
  // browser's own certified device key may fill it in a Settings read.
  const continuity = 'devices/{device}/settings/continuity';
  const device = client.peer?.live?.publisherId;
  let deviceReading = null;
  if (typeof device === 'string' && /^[a-f0-9]{64}$/i.test(device)) {
    try {
      deviceReading = extractReadingRecord(await client.read('so.tilo.settings', continuity.replace('{device}', device)));
    } catch { /* an unreadable setting clears the last reading */ }
  }
  pushReading(continuity, deviceReading);

  // `so.tilo.devices` -> `session:devices` (properly unwrapping `.records`)
  try {
    const devRead = await client.read('so.tilo.devices', 'devices');
    const devVal = extractReadingRecord(devRead);
    const rawDevices = Array.isArray(devVal?.devices)
      ? devVal.devices
      : (Array.isArray(devRead?.devices) ? devRead.devices : []);
    const deviceList = rawDevices.map(d => ({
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
    const wsKey = client.workspace || 'current';
    const wsName = client.workspaceName || 'Workspace';
    let workspaces = [{key: wsKey, name: wsName}];
    try {
      const listedWs = typeof client.peer?.personalWorkspaces === 'function'
        ? await client.peer.personalWorkspaces()
        : (typeof client.peer?.workspaces?.list === 'function' ? await client.peer.workspaces.list() : null);
      if (Array.isArray(listedWs) && listedWs.length > 0) {
        workspaces = listedWs.map(w => ({
          key: String(w.workspace ?? w.id ?? w.key ?? ''),
          name: String(w.name || 'Workspace'),
        })).filter(w => w.key);
        if (wsKey && !workspaces.some(w => w.key === wsKey)) {
          workspaces.unshift({key: wsKey, name: wsName});
        }
      }
    } catch {}
    pushReading('session:devices', {
      devices: deviceList,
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
  } catch {}
}

// Task.notes has a stable field id in apps/tl/tasks/app.ids. Project.notes
// uses another field. The running package checks the actual type and binding.
const taskNotes = (app, field) => app === 'so.tilo.tasks' && field === 'ftjnco6i';

export function paragraphOrigin(app, control) {
  const {record, field} = control.dataset;
  if (app !== 'so.tilo.notes' && !taskNotes(app, field)) return null;
  return {record, field, before:control.value};
}

export async function sendParagraph(client, app, p, resource, connected) {
  if (!connected()) throw new Error('The workspace is disconnected. Copy your edit before leaving.');
  if ((app !== 'so.tilo.notes' && (!taskNotes(app, p._note.field) || p.action !== 'edit-block'
          || !p.argument.block.startsWith(p._note.field + '.') || p.resource !== p._note.record))
      || !resource.startsWith(`tl:${app}:`) || !resource.includes('/')) {
    throw new Error('The note changed. Copy your edit before reopening it.');
  }
  const target = await client.resolveTarget(app, p.action, {resource});
  if (!connected() || target?.provider !== app
      || target.address?.resource !== resource || target.address.action !== p.action) {
    throw new Error('You can’t save this note here. Copy your edit before leaving.');
  }
  // Creation can promote a provisional id. Qualify the paragraph only after
  // resolving the final receiver, without rewriting any of its words.
  return client.invoke(target, {...p.argument, block: `${resource}#${p.argument.block}`});
}

/**
 * Merge newly pressed edit actions into the pending batch, keeping one entry per
 * field or paragraph: a later edit to the same target replaces the earlier
 * one, while edits to other targets in the same debounce window are kept.
 */
export function mergePendingEdits(pending, incoming) {
  const merged = new Map();
  // A local edit has a fresh invocation for each keystroke. A suspended
  // call needs its own answer, even if its payload looks like an edit.
  const local = p => typeof p?.resource === 'string' && p.resource.trim()
    && p.call_id == null && !p.opens && !p.resource_params?.length
    && Object.keys(p).every(k => ['app', 'workspace', 'provider', 'resource', 'action', 'argument',
      'invocation', 'opens', 'resource_params', 'call_id', '_note'].includes(k));
  const passage = p => {
    const field = p?._note?.field;
    const arg = p?.argument;
    return field && local(p) && p.action === 'edit-block'
      && typeof arg?.before === 'string' && typeof arg.text === 'string'
      && Object.keys(arg).length === 3 && typeof arg.block === 'string'
      && arg.block.startsWith(field + '.') && /^\d+$/.test(arg.block.slice(field.length + 1));
  };
  // Only absolute writes can replace one another. A command between
  // writes may observe the first value, so start a new group after it.
  let group = 0;
  const keyOf = p => {
    const arg = p.argument;
    const key = (...parts) => JSON.stringify([group, p.app, p.workspace, p.provider, p.resource, ...parts]);
    if (p._note) {
      // Older editors sent an absolute paragraph (including deletion)
      // with no captured draft. Never serialize a live peer or control.
      if (Object.keys(p._note).length === 0 && typeof arg?.block === 'string' && arg.block
          && Object.keys(arg).every(k => k === 'block' || k === 'text')
          && ((p.action === 'edit-block' && typeof arg.text === 'string')
            || (p.action === 'delete-block' && arg.text == null))) {
        return key('paragraph', arg.block);
      }
    } else if (p.action === 'edit' && p.invocation == null
        && typeof arg?.text === 'string' && Object.keys(arg).length === 1) {
      return key('edit');
    } else if (typeof arg?.field === 'string' && arg.field.trim() && Object.keys(arg).length === 2
        && ((p.action === 'edit-text' && typeof arg.value === 'string')
          || (p.action === 'edit-flag' && typeof arg.value === 'boolean'))) {
      return key(p.action, arg.field);
    }
    return null;
  };
  for (const p of [...(pending ?? []), ...(incoming ?? [])]) {
    if (passage(p)) {
      // A split changes the ordinals of later edits. Compose only against
      // the preceding output, otherwise preserve the signed action order.
      const entries = [...merged.entries()];
      const [key, prior] = entries.at(-1) ?? [];
      const arg = prior?.argument;
      if (passage(prior) && prior.resource === p.resource
          && prior._note.record === p._note.record && prior._note.sequence === p._note.sequence
          && prior.app === p.app && prior.workspace === p.workspace && prior.provider === p.provider
          && prior._note.peer === p._note.peer && prior._note.person === p._note.person
          && prior._note.workspace === p._note.workspace && prior._note.field === p._note.field) {
        const offset = Number(p.argument.block.split('.').at(-1)) - Number(arg.block.split('.').at(-1));
        const lines = arg.text.split('\n');
        const count = p.argument.before.split('\n').length;
        if (offset >= 0 && offset + count <= lines.length
            && lines.slice(offset, offset + count).join('\n') === p.argument.before) {
          lines.splice(offset, count, p.argument.text);
          merged.set(key, {...p, argument: {...arg, text: lines.join('\n')}});
          continue;
        }
      }
    }
    const key = local(p) ? keyOf(p) : null;
    if (key == null) {
      group++;
      merged.set(Symbol(), p);
    } else {
      merged.delete(key);
      merged.set(key, p);
    }
  }
  return [...merged.values()];
}

/**
 * Whether a live workspace change for `app` should trigger re-hydration of an open window:
 * matches the app itself, its `use`d dependencies, and workspace governance/membership/access
 * updates that can grant or revoke read access to private documents.
 */
export function isHydrationRelevantApp(app, watchedApps) {
  if (!app) return false;
  if (watchedApps && watchedApps.has(app)) return true;
  const lower = String(app).toLowerCase();
  return (
    lower === 'workspace'
    || lower === 'tilo.workspace'
    || lower === 'governance'
    || lower.startsWith('workspace/')
    || lower.includes('governance')
    || lower.includes('policy')
    || lower.includes('member')
    || lower.includes('grant')
    || lower.includes('access')
  );
}

function isAuthoritativeDenialOrAbsence(err) {
  const code = String(err?.code ?? '').toLowerCase();
  const msg = String(err?.message ?? err ?? '').toLowerCase();
  return (
    isAuthoritativeAccessRefusal(err)
    || code === 'not-found'
    || code === 'absent'
    || /not found|no record|no document|absent/.test(msg)
  );
}

/**
 * Authoritatively read all readable workspace CRDT documents for `watchedApps` and compute which
 * previously hydrated document keys must be forgotten via `Store::forget_document` after access
 * withdrawal (including when a member loses their last readable document).
 *
 * Personal roots (`so.tilo.settings`) and local drafts never present in `hydratedDocKeys` are
 * never added to `forget`, and transient transport failures never wipe already-hydrated docs.
 */
export async function collectWorkspaceRecords({
  resolvedAppId,
  watchedApps,
  client,
  hydratedDocKeys = new Map(),
}) {
  const byId = new Map();
  const forgetSet = new Set();
  const nextKeysByApp = new Map();
  const commit = () => {
    for (const [appId, keys] of nextKeysByApp) {
      hydratedDocKeys.set(appId, keys);
    }
  };
  if (resolvedAppId === 'so.tilo.settings') {
    return {byId, forget: [], nextHydratedDocKeys: nextKeysByApp, commit};
  }
  const reads = [...watchedApps].map(async id => {
    if (id === 'so.tilo.settings') return;
    const prevKeys = hydratedDocKeys.get(id) ?? new Set();
    const presentKeys = new Set();
    const transientFailedKeys = new Set();
    let authoritative = false;
    let wildcardTransientFailure = false;
    try {
      const docKeys = new Set();
      let useFallback = true;
      try {
        const storeListing = await client.read(`store:${id}`, '', {answer: 'listing', throwOnError: true});
        if (Array.isArray(storeListing?.records)) {
          useFallback = false;
          authoritative = true;
          const storeDocs = storeListing.records;
          for (const entry of storeDocs) {
            const docId = String(entry?.record ?? '').trim();
            if (docId) docKeys.add(docId);
          }
        }
      } catch (err) {
        if (isAuthoritativeDenialOrAbsence(err)) {
          // A denied listing withdraws the cached documents. Only a missing
          // listing needs the older resource lookup.
          useFallback = !isAuthoritativeAccessRefusal(err);
          authoritative = true;
        }
      }
      if (useFallback) {
        try {
          const listing = await client.read(id, '', {answer: 'listing', throwOnError: true});
          if (Array.isArray(listing?.records)) {
            authoritative = true;
            const listed = listing.records;
            for (const entry of listed) {
              const r = String(entry?.record ?? entry?.id ?? '').trim();
              if (!r) continue;
              const kind = String(entry?.kind ?? '').trim();
              const slash = r.indexOf('/');
              if (slash < 0) {
                if (kind) docKeys.add(`*/${kind}#0`);
                docKeys.add(`*/${r}#0`);
                if (kind) docKeys.add(`*/${kind}/${r}~0`);
              } else {
                const parent = r.slice(0, slash);
                if (parent) docKeys.add(`*/${parent}#0`);
                docKeys.add(`*/${r}#0`);
                if (kind) docKeys.add(`*/${kind}/${r}~0`);
              }
            }
          }
        } catch (err) {
          if (isAuthoritativeDenialOrAbsence(err)) {
            authoritative = true;
          } else {
            throw err;
          }
        }
      }
      if (!authoritative && docKeys.size === 0) {
        docKeys.add('');
      }
      await Promise.all([...docKeys].map(async targetRec => {
        try {
          const reading = await client.read(id, targetRec, {answer: 'document', throwOnError: true});
          if (!Array.isArray(reading?.records)) {
            if (targetRec) {
              transientFailedKeys.add(targetRec);
            } else {
              wildcardTransientFailure = true;
            }
            return;
          }
          authoritative = true;
          for (const rec of reading.records) {
            if (typeof rec?.document === 'string' && rec.document.length > 0) {
              const key = targetRec || String(rec.id ?? rec.record ?? `${id}:*`);
              presentKeys.add(key);
              if (!byId.has(key)) byId.set(key, {id: key, document: rec.document});
            }
          }
        } catch (err) {
          if (!isAuthoritativeDenialOrAbsence(err)) {
            if (targetRec) {
              transientFailedKeys.add(targetRec);
            } else {
              wildcardTransientFailure = true;
            }
          }
        }
      }));
      if (authoritative && !wildcardTransientFailure) {
        const nextKeys = new Set(presentKeys);
        for (const oldKey of prevKeys) {
          if (presentKeys.has(oldKey)) continue;
          if (transientFailedKeys.has(oldKey)) {
            nextKeys.add(oldKey);
          } else {
            forgetSet.add(oldKey);
          }
        }
        nextKeysByApp.set(id, nextKeys);
      } else if (presentKeys.size > 0) {
        const merged = new Set(prevKeys);
        for (const k of presentKeys) merged.add(k);
        nextKeysByApp.set(id, merged);
      }
    } catch (err) {
      if (!/not found|no record|no document/i.test(String(err?.message ?? err))) {
        console.warn(`tilolang-web read ${id} failed:`, err);
      }
    }
  });
  await Promise.all(reads);
  return {byId, forget: [...forgetSet], nextHydratedDocKeys: nextKeysByApp, commit};
}
