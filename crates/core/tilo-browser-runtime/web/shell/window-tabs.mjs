/** A window group in the local web desktop. A tab owns one mounted view.
 * The session bar visits addresses the person submitted in that view.
 * A frame's own links and redirects belong to the outer browser. */
import {localeMessages, localized} from '../arrival.mjs';
import {invocationFailureKind, isAuthoritativeAccessRefusal, normalizeActionName} from './client.mjs';

// A catalogue miss concerns a command in this session. It says nothing
// about the frame's load state or how many records the library holds.
export function browserCommandFailure(pressed, error, messages) {
  const name = normalizeActionName(pressed.action);
  const find = name === 'find-in-page' || name === 'find-page-text';
  const filter = name === 'set-library-filter' || name === 'clear-library-filter';
  const section = name === 'open-library' && pressed.argument?.section;
  if (!find && !filter && section !== 'history' && section !== 'bookmarks') return null;

  const unavailable = invocationFailureKind(error) === 'unavailable';
  const text = unavailable ? '' : String(error?.message ?? error ?? '').trim();
  if (!unavailable && (isAuthoritativeAccessRefusal(error) || /^(refused|not permitted)$|may not invoke|access denied/i.test(text))) {
    return localized(messages, 'window-command-refused', 'The workspace refused this command. Check your access.');
  }
  if (text === 'Action cancelled') return localized(messages, 'window-command-cancelled', 'Command cancelled.');
  if (text === 'Workspace actions are not connected' || text === 'Workspace session closed') {
    return localized(messages, 'window-command-offline', 'Workspace commands are disconnected. Check your connection.');
  }
  // Keep pending, unknown and authored errors on the ordinary feedback path.
  const missing = unavailable || text === `Action "${pressed.action}" is not offered on "so.tilo.browser" for this caller`
    || ['not-offered', 'unknown-action', 'not-supported'].includes(error?.code)
    || /^(?:not[- ]offered|unknown[- ]action|not[- ]supported|no such action)$/i.test(text);
  if (find && (missing || text === "this app's window shows no page")) {
    return localized(messages, 'window-page-find-missing',
      'Page search isn’t available here. For embedded pages, try your browser’s Find command.');
  }
  if (!missing) return null;
  if (filter) return localized(messages, 'window-filter-missing', 'The library filter isn’t available in this session.');
  return section === 'history'
    ? localized(messages, 'window-history-missing', 'The history command isn’t available in this session. The list may be incomplete.')
    : localized(messages, 'window-bookmarks-missing', 'The bookmarks command isn’t available in this session. The list may be incomplete.');
}

// Only a bare SearchButton reaches this fallback. An authored event or
// bound control keeps its normal handler, including keyboard cancellation.
export function explainWindowSearch(button, messages, notify) {
  if (!button || button.disabled || button.dataset.a !== 'search' ||
      button.closest('[data-ev], [data-bind], [inert], [aria-disabled="true"]')) return;
  const menu = button.closest('details.w-overflow-menu:not([open])');
  (menu?.querySelector(':scope > summary') ?? button).focus({preventScroll:true});
  notify(localized(messages, 'window-search-missing', 'Search isn’t available in this view.'));
}

const MEMORY = 'tilo-window-group';

// An edit can belong to the same person through a reconnect. Identifying
// its author is independent of permission to visit a site.
function draftOwner(peer, state = peer.getSnapshot?.()) {
  const scope = peer.resourceScope;
  if (!scope?.hostDevice || !scope.origin || !scope.workspace || scope.workspace !== peer.workspace ||
      !peer.actions || peer.actions.retired?.aborted || !peer.userPublicKey || !state?.deviceId) return null;
  return JSON.stringify([scope.origin, scope.hostDevice, peer.userPublicKey, scope.workspace, state.deviceId]);
}

// A copied sessionStorage (a duplicated outer tab) isn't a new admission.
// The host, person, workspace and device must all still be admitted.
function admitted(peer) {
  const state = peer.getSnapshot?.();
  if (state?.phase !== 'ready' || state.health?.transport?.authenticated !== true ||
      state.health.transport.phase !== 'connected') return null;
  return draftOwner(peer, state);
}

async function fingerprint(scope) {
  const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(scope));
  return Array.from(new Uint8Array(bytes), n => n.toString(16).padStart(2, '0')).join('');
}

// Only the site the person started from. Never keep a path, query, fragment,
// user info, page title, form, draft or the in-memory back/forward list.
function site(address) {
  if (!address || !/^https?:\/\//.test(address)) return '';
  try {
    const url = new URL(address);
    return url.username || url.password ? '' : url.origin;
  } catch { return ''; }
}

function takeReload(win, key) {
  try {
    const text = win.sessionStorage.getItem(key);
    win.sessionStorage.removeItem(key);
    if (text && win.performance.getEntriesByType('navigation')[0]?.type === 'reload') return JSON.parse(text);
  } catch { /* A private browser can disable storage. Live views still work. */ }
  return null;
}

export function takeWindowGroup(win) {
  return takeReload(win, MEMORY);
}

// A first question has no conversation resource yet. Hand the text to a
// reload of this tab only, never to the workspace or to a different device.
export function keepQuestion(win, peer, view) {
  const key = 'tilo-unsent-question';
  let saved = takeReload(win, key);
  const owner = admitted(peer);
  const scope = owner && fingerprint(owner).catch(() => null);
  let bound = null;
  let disposed = false;
  const current = () => !disposed && bound && admitted(peer) === owner;
  // The transport can retire before pagehide. Bind the edit while its
  // author is known, then check it still belongs to the same live control.
  let edit = null;
  function changed(event) {
    const draft = view()?.questionDraft(event.target);
    if (draft) {
      saved = null;
      edit = draft.text && current() ? draft : null;
    }
  }
  function leave(event) {
    if (event.persisted || !bound || disposed) return;
    const draft = view()?.questionDraft();
    if (draft && (!edit || draft.key !== edit.key || draft.record !== edit.record || draft.text !== edit.text)) return;
    const pending = draft ?? saved;
    if (!pending?.text) return;
    try { win.sessionStorage.setItem(key, JSON.stringify({...pending, scope:bound})); }
    catch { /* The browser can deny storage. */ }
  }
  win.addEventListener('input', changed, true);
  win.addEventListener('pagehide', leave);
  const ready = Promise.resolve(scope).then(value => {
    bound = value;
    if (!current() || saved?.scope !== bound) saved = null;
  });
  return {
    async restore(handle, final = false) {
      if (!saved) return;
      await ready;
      if (handle !== view() || !saved) return;
      if (!current() || handle.restoreQuestion(saved) || final) saved = null;
    },
    dispose() {
      disposed = true;
      saved = null;
      win.removeEventListener('input', changed, true);
      win.removeEventListener('pagehide', leave);
    },
  };
}

function restored(saved, app, scope) {
  if (!scope || saved?.scope !== scope || saved.app !== app || !Array.isArray(saved.tabs)) return false;
  const ids = new Set();
  for (const row of saved.tabs) {
    if (!row) return false;
    const {number, origin} = row;
    if (!Number.isSafeInteger(number) || number < 1 || ids.has(number) ||
        typeof origin !== 'string' || origin !== site(origin)) return false;
    ids.add(number);
  }
  return ids.has(saved.active);
}

export const WINDOW_TABS_CSS = `
.w-window-group, .w-window-panel {
  flex: 1 1 0%; min-width: 0; min-height: 0; display: flex; flex-direction: column;
}
.w-window-group[hidden], .w-window-group [hidden].w-window-panel,
.w-window-group > .w-window-bar[hidden], .w-window-group > .w-window-bar [hidden] { display: none !important; }
/* Collapsing a live frame to display:none can reset its document scroll.
   Keep only parked Browser pages laid out, outside the active panel flow. */
.w-window-group:has(.w-webview-frame) {
  display: grid; grid-template: auto minmax(0, 1fr) / minmax(0, 1fr);
  container: browser-pane / size; height: 100%;
}
/* The keyboard and rail can leave a short pane in a tall window. Keep
   the duplicate-tab action on the strip, never abbreviate confirmation. */
@container browser-pane (max-height: 20rem) {
  /* Only the narrow strip wraps this action onto a second row. */
  @container (max-width: 520px) {
    .w-window-group > .w-window-bar > button.w-window-again {
      order: 0; flex: none; width: 44px; min-height: 44px; padding: 0;
    }
    .w-window-again > span { display: none; }
    .w-window-again::before {
      content: '↗'; display: inline-grid; place-items: center;
      width: 20px; height: 17px; border: 2px solid currentColor;
      border-radius: 5px 5px 2px 2px; font: bold 16px/1 sans-serif;
      vertical-align: middle;
    }
  }
}
.w-window-group > .w-window-panel { grid-area: 2 / 1; }
.w-window-group[aria-busy=true] .w-webview-frame { visibility: hidden; pointer-events: none; }
.w-window-group > .w-window-panel[hidden]:has(.w-webview-frame) {
  display: flex !important; visibility: hidden;
  opacity: 0; pointer-events: none; overflow: clip;
}
.w-window-group[hidden]:has(.w-webview-frame) {
  display: grid !important; position: absolute; inset: 0;
  visibility: hidden; opacity: 0; pointer-events: none; overflow: clip;
}
.w-window-group[hidden] > .w-window-panel > .ts-tl-host:has(.w-webview-frame),
.w-window-group > .w-window-panel[hidden] > .ts-tl-host:has(.w-webview-frame) { display: flex !important; }
.w-window-group > .w-window-bar {
  display: flex; align-items: center; height: auto; flex-wrap: wrap; flex: none; gap: 4px; padding: 2px 8px;
  color: var(--tilo-text); background: var(--tilo-sidebar, var(--tilo-ground));
  border-block-end: 1px solid var(--tilo-border); container-type: inline-size;
}
/* A collapsed frame can forget its scroll position. Leave the covered
   page its viewport without taking space from the active detail. */
.w-window-panel .w-nav-content:has(> [data-covered-page]) { position: relative; }
.w-window-panel .w-nav-content > [data-covered-page] {
  position: absolute; inset: 0; visibility: hidden; opacity: 0; pointer-events: none; overflow: clip;
}
.w-window-tabs.w-tab-strip {
  display: flex; min-width: 0; flex: 1; gap: 4px; overflow-x: auto;
  overscroll-behavior-inline: contain; scrollbar-width: thin; padding: 2px; background: transparent; border: 0;
}
.w-window-tab {
  display: flex; min-width: 0; align-items: center; flex: 0 0 clamp(132px, 22cqi, 230px);
  border-radius: 9px; background: transparent; box-shadow: inset 0 0 0 1px var(--tilo-border);
}
.w-window-tab:has([aria-selected=true]) {
  background: var(--tilo-ground); box-shadow: inset 0 -2px var(--tilo-accent), inset 0 0 0 1px var(--tilo-border);
}
.w-window-group > .w-window-bar button {
  min-width: 34px; min-height: 34px; flex: none; font: inherit; border-radius: 8px;
  border: none; background: transparent; color: inherit; cursor: pointer; padding: 0 7px;
}
.w-window-group > .w-window-bar button:disabled { cursor: default; opacity: .4; }
.w-window-group > .w-window-bar button:enabled:hover { background: var(--tilo-selected, var(--tilo-raised)); }
.w-window-group > .w-window-bar button:focus-visible { outline: 2px solid var(--tilo-focus, var(--tilo-accent, currentColor)); outline-offset: -2px; }
.w-window-group > .w-window-bar .w-window-icon { display: grid; place-items: center; font-size: 20px; line-height: 1; }
.w-window-tabs .w-window-tab .w-window-title {
  font-size: 13px; font-weight: 500; text-align: start; justify-content: start;
  flex: 1 1 auto; padding-inline-start: 12px;
}
.w-window-title.w-tab > span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.w-window-tabs .w-window-tab .w-window-title[aria-selected=true] { font-weight: 600; }
.w-window-group .w-window-bar :is(.w-window-resume, .w-window-again) {
  font-size: 13px; max-width: 38%; overflow-wrap: anywhere;
  background: color-mix(in srgb, var(--tilo-accent) 12%, transparent);
}
.w-window-choice {
  box-sizing: border-box; max-width: min(25rem, 94vw); max-height: 94dvh; overflow: auto;
  color: var(--tilo-text); background: var(--tilo-ground); border: 1px solid var(--tilo-border);
  border-radius: 12px; padding: 12px; font: inherit;
}
.w-window-choice p { margin: 0 0 8px; overflow-wrap: anywhere; }
.w-window-choice button { display: block; width: 100%; min-height: 36px; margin-top: 4px; }
.w-window-step { display: flex; }
.w-window-step:dir(rtl) { scale: -1 1; }
@container (max-width: 520px) {
  .w-window-group > .w-window-bar button { min-height: 42px; min-width: 40px; }
  .w-window-step:not(:has(button:enabled)) { display: none; }
  .w-window-tab { flex-basis: min(100%, clamp(130px, 50% - 2px, 205px)); }
  .w-window-group .w-window-bar :is(.w-window-resume, .w-window-again) { order: 1; max-width: 100%; flex-basis: 100%; }
}
`;

/** The same desktop.window and desktop:chrome actions the shell emits.
 * Only mounted local windows in this group are valid action receivers. */
export function focusLauncherTab(groups, pressed, activate) {
  const resource = String(pressed.resource ?? '').replace(/^tl:so\.tilo\.session:/, '');
  const owners = [];
  for (const [slug, group] of groups) {
    for (const tab of group.readings?.(true) ?? []) {
      if (tab.opens_tabs && resource === 'desktop:tab:' + tab.key) owners.push([slug, group]);
    }
  }
  if (owners.length !== 1) return false;
  const [[slug, group]] = owners;
  activate(slug);
  // Activation can remount a group or retire its session. The normal
  // session handler rechecks visibility, admission and the live key.
  return groups.get(slug) === group && group.session({...pressed, action:'focus'});
}

export function mountWindowGroup({container, client, app, locale, saved, mount, changed, dispatch, mayOpen}) {
  const doc = container.ownerDocument, win = doc.defaultView, peer = client.peer;
  const group = 'web-' + win.crypto.randomUUID();
  const tabs = [];
  let current, language, blank, number = 0, disposed = false, visible = true;
  let scope, owner, approvedSession, revision = 0;
  const say = (key, fallback, args) => localized(language, 'window-' + key, fallback, args);
  function add(parent, tag, name) {
    const el = doc.createElement(tag);
    el.className = 'w-window-' + name;
    if (tag === 'button') el.type = 'button';
    parent.append(el);
    return el;
  }
  function label(el, text) {
    el.title = text;
    el.setAttribute('aria-label', text);
  }
  function action(parent, icon, run) {
    const el = add(parent, 'button', 'icon');
    el.textContent = icon;
    el.onclick = event => { if (event.isTrusted) run(event); };
    return el;
  }
  const root = add(container, 'div', 'group');
  const bar = add(root, 'div', 'bar');
  bar.hidden = true;
  const step = add(bar, 'div', 'step');
  const press = (action, event, argument, resource = 'desktop:chrome') =>
    dispatch({app:'so.tilo.session', resource, action, argument}, event);
  const back = action(step, '‹', event => press('bar-back', event, {tab:current.key}));
  const forward = action(step, '›', event => press('bar-forward', event, {tab:current.key}));
  const list = add(bar, 'div', 'tabs');
  list.classList.add('w-tab-strip', 'w-seg-group');
  list.setAttribute('role', 'tablist');
  // Opening the blank tab grants no navigation. Only a second trusted
  // activation in that tab can submit the previously accepted address.
  let offer;
  const again = add(bar, 'button', 'again');
  const againText = add(again, 'span', 'again-text');
  again.onclick = event => {
    const source = current;
    if (!event.isTrusted || again.hidden || !source) return;
    if (!usable() || !canRepeat(source)) return render();
    create(event);
    if (current !== source && usable() && canRepeat(source)) {
      offer = {source, target:at(source)};
      render();
    }
  };
  const resume = add(bar, 'button', 'resume');
  resume.onclick = event => visit(event, 0);
  root.addEventListener('keydown', event => {
    if (offer && event.isTrusted && event.key === 'Escape' && !event.isComposing && !event.defaultPrevented) {
      event.preventDefault();
      cancelOffer();
    }
  });
  const create = event => press('open-app', event, {app, beside:current.key});
  const plus = action(bar, '+', create);
  const focus = (tab, event) => press('focus', event, {}, 'desktop:tab:' + tab.key);
  const close = (tab, event) => press('close-tab', event, {}, 'desktop:tab:' + tab.key);
  const allowed = () => approvedSession && approvedSession === peer.actions && owner && owner === admitted(peer);
  const usable = () => !disposed && visible && allowed();
  const at = (tab, by = 0) => tab.visits[tab.index + by];
  const origin = tab => tab.resume || site(at(tab));

  // Keep a visible tab in reach when the strip narrows. Scrolling away to
  // look at other tabs is deliberate. Follow again on return or selection.
  let stripWidth = 0, followSelection = true;
  function alignStrip(selecting = false) {
    const previous = stripWidth;
    stripWidth = list.clientWidth;
    if (selecting) followSelection = true;
    if (!current || !stripWidth) return;
    const box = list.getBoundingClientRect();
    const tab = current.item.getBoundingClientRect();
    const left = Math.min(0, tab.left - box.left) || Math.max(0, tab.right - box.right);
    if (Math.abs(left) < 1) followSelection = true;
    else if (selecting || (followSelection && previous !== stripWidth)) {
      list.scrollBy({left, behavior:'instant'});
    } else followSelection = false;
  }
  const stripSize = new win.ResizeObserver(() => alignStrip());
  stripSize.observe(list);
  list.onscroll = () => alignStrip();

  function forget() {
    try { win.sessionStorage.removeItem(MEMORY); } catch { /* Storage is optional. */ }
  }
  function remember() {
    if (!allowed() || !scope) return;
    if (!tabs.some(origin)) return forget();
    try {
      win.sessionStorage.setItem(MEMORY, JSON.stringify({scope, app, active:current.number,
        tabs:tabs.map(tab => ({number:tab.number, origin:origin(tab)}))}));
    } catch { forget(); }
  }
  function caption(tab) {
    const url = origin(tab);
    const name = url ? say('from', 'From { $site }', {site:new URL(url).host}) : say('new', 'New tab');
    return tab.number + ' · ' + name;
  }
  function readings(forLauncher = false) {
    if (disposed || !allowed() || (!visible && !forLauncher)) return [];
    let behind = 0;
    return tabs.map(tab => ({
      key:tab.key, group_key:group, title:caption(tab), opens_tabs:true,
      tab_index:tab === current ? 0 : ++behind, focused:visible && tab === current,
    }));
  }
  function canRepeat(tab) {
    return tab.accepted === peer.actions && at(tab) && tabs.includes(tab) &&
      tab.view?.canRepeatAddress(at(tab));
  }
  function cancelOffer() {
    if (!offer) return;
    offer = null;
    render();
  }
  function render() {
    if (!current || disposed) return;
    const enabled = usable();
    root.ariaBusy = owner && !allowed() ? 'true' : 'false';
    const returnToAddress = doc.activeElement === resume && !offer && !current.resume;
    bar.hidden = !owner;
    label(list, say('tabs', 'Tabs'));
    label(plus, say('new', 'New tab'));
    label(back, say('back', 'Previous starting address'));
    label(forward, say('forward', 'Next starting address'));
    plus.disabled = !enabled;
    back.disabled = !enabled || !at(current, -1);
    forward.disabled = !enabled || !at(current, 1);
    again.hidden = !enabled || !canRepeat(current);
    const againLabel = say('again', 'Open starting address in a new tab…');
    if (againText.textContent !== againLabel) {
      againText.textContent = againLabel;
      label(again, againLabel);
    }
    resume.hidden = !current.resume && !offer;
    resume.disabled = !enabled || !current.view?.addressReady();
    resume.textContent = current.resume ? say('resume', 'Open { $site }/', {site:current.resume}) : '';
    if (offer) {
      resume.disabled = !enabled || !current.ready || !current.view?.emptyAddress();
      resume.textContent = say('confirm-start', 'Open starting address on { $site }', {site:new URL(offer.target).host});
    }
    label(resume, resume.textContent);
    if (returnToAddress && visible) current.view?.focusAddress();
    for (const tab of tabs) {
      const selected = tab === current;
      tab.button.disabled = tab.close.disabled = !enabled;
      tab.button.tabIndex = selected ? 0 : -1;
      tab.button.setAttribute('aria-selected', String(selected));
      tab.button.classList.toggle('active', selected);
      const name = caption(tab);
      if (tab.title.textContent !== name) tab.title.textContent = name;
      label(tab.button, name);
      label(tab.close, say('close', 'Close tab { $name }', {name}));
      tab.close.tabIndex = selected ? 0 : -1;
    }
    changed();
  }
  function moved(tab, source, submitted) {
    if (disposed || !tabs.includes(tab)) return;
    if (submitted || at(tab) !== source) dismissChoice();
    if (submitted && submitted === source && site(source) && usable() && tab === current) {
      tab.accepted = peer.actions;
      tab.resume = '';
      if (tab.stepping && source === at(tab, tab.stepping)) tab.index += tab.stepping;
      else if (source !== at(tab)) {
        tab.visits.splice(++tab.index, Infinity, source);
      }
    } else if (at(tab) && at(tab) !== source) {
      // A removed or rebound page releases its whole navigation context.
      tab.accepted = null;
      if (offer?.source === tab) offer = null;
      tab.visits.length = 0;
      tab.index = -1;
    } else return;
    remember();
    render();
    // A transiently wider strip can clamp its scroll offset and settle at
    // the same width, with no resize callback. Measure the final bar on a
    // submission only if the person was still following the selected tab.
    if (followSelection && submitted && at(tab) === submitted && tab === current) alignStrip(true);
  }
  let choice;
  function dismissChoice() {
    const dialog = choice;
    choice = null;
    dialog?.close();
    dialog?.remove();
  }

  // The saved addresses describe intent, never the live document. Removing
  // a fragment needs a fresh frame even if these two starts share a base.
  function chooseVisit(tab, by, target) {
    const source = at(tab), index = tab.index, session = peer.actions;
    const frame = tab.panel.querySelector('.w-webview > iframe.w-webview-frame[sandbox]');
    const valid = () => usable() && session === peer.actions && canRepeat(tab) &&
      tab.index === index && at(tab) === source && at(tab, by) === target &&
      frame?.isConnected && tab.panel.contains(frame) && frame.getAttribute('src') === source;
    if (!valid()) return;
    const trigger = by < 0 ? back : forward;
    const dialog = choice = add(root, 'dialog', 'choice');
    const message = add(dialog, 'p', 'warning');
    message.id = group + '-warning';
    message.textContent = say('history-warning', 'Opening the starting address here reloads the page. You may lose what you typed.');
    dialog.setAttribute('aria-describedby', message.id);
    dialog.setAttribute('aria-label', trigger.title);
    function option(text, run) {
      const button = add(dialog, 'button', 'option');
      button.textContent = text;
      button.onclick = event => {
        if (!event.isTrusted || choice !== dialog || !dialog.open) return;
        dismissChoice();
        if (current !== tab || !valid()) return;
        if (run) run(event);
        else trigger.focus();
      };
    }
    option(say('history-cancel', 'Cancel'));
    option(say('history-keep', 'Keep page and open a new tab…'), event => {
      create(event);
      if (current !== tab && valid()) {
        offer = {source:tab, target, valid};
        render();
      }
    });
    option(say('history-reload', 'Reload here'), event => stepTo(tab, by, target, event));
    dialog.oncancel = event => {
      event.preventDefault();
      if (choice === dialog) {
        dismissChoice();
        if (current === tab && valid()) trigger.focus();
      }
    };
    dialog.onkeydown = event => {
      event.stopPropagation();
      if (event.repeat && event.key === 'Enter') event.preventDefault();
    };
    dialog.showModal();
  }

  function visit(event, by) {
    const tab = current;
    if (!by && offer) {
      if (!event?.isTrusted || resume.hidden) return;
      if (!usable()) return cancelOffer();
      if (resume.disabled) return;
      const {source, target, valid} = offer;
      cancelOffer();
      if ((valid ? valid() : canRepeat(source) && at(source) === target) && current === tab && tab.view?.emptyAddress()) {
        tab.view.submitAddress(event, target, '');
      }
      return;
    }
    const target = by ? at(tab, by) : tab.resume && tab.resume + '/';
    if (!target || !event?.isTrusted || !usable() || !tab.view || tab.stepping) return;
    dismissChoice();
    const source = at(tab);
    if (by && source?.includes('#') && !target.includes('#') &&
        new URL(source).href.split('#', 1)[0] === new URL(target).href) {
      return chooseVisit(tab, by, target);
    }
    stepTo(tab, by, target, event);
  }
  function stepTo(tab, by, target, event) {
    tab.stepping = by;
    try { tab.view.submitAddress(event, target, at(tab)); }
    finally { tab.stepping = 0; }
  }

  function make(row) {
    const id = row?.number ?? number + 1;
    number = Math.max(number, id);
    const key = group + '-' + id;
    const item = add(list, 'div', 'tab');
    item.setAttribute('role', 'presentation');
    const button = add(item, 'button', 'title');
    button.classList.add('w-tab', 'w-seg');
    button.dataset.val = key;
    const title = add(button, 'span', 'caption');
    button.id = key;
    button.setAttribute('role', 'tab');
    const panel = add(root, 'div', 'panel');
    panel.hidden = true;
    panel.id = key + '-panel';
    panel.setAttribute('role', 'tabpanel');
    panel.tabIndex = -1;
    panel.setAttribute('aria-labelledby', key);
    button.setAttribute('aria-controls', panel.id);
    const tab = {number:id, key, item, button, title, panel, resume:row?.origin || '', visits:[], index:-1};
    tab.close = action(item, '×', event => close(tab, event));
    button.onclick = event => { if (event.isTrusted) focus(tab, event); };
    button.onkeydown = event => {
      if (!event.isTrusted || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || event.isComposing) return;
      const index = tabs.indexOf(tab);
      const direction = list.matches(':dir(rtl)') ? -1 : 1;
      const keys = {ArrowLeft:index - direction, ArrowRight:index + direction, Home:0, End:tabs.length - 1};
      if (Object.hasOwn(keys, event.key)) focus(tabs[(keys[event.key] + tabs.length) % tabs.length], event);
      else if (event.key === 'Delete' && !event.repeat) close(tab, event);
      else if (event.key === 'Insert' && !event.repeat) create(event);
      else return;
      event.preventDefault();
    };
    tabs.push(tab);
    return tab;
  }

  function select(tab, address = false, moveFocus = true) {
    dismissChoice();
    if (current !== tab || !tab.view) {
      offer = null;
      if (current) {
        current.panel.inert = true;
        current.panel.hidden = true;
        current.view?.setVisible(false);
        current.entryRevision = null;
      }
      current = tab;
      tab.panel.hidden = false;
      tab.panel.inert = false;
      if (!tab.view) {
        tab.view = mount(tab.panel, {
          focusAddress:address,
          commandFailure:(pressed, error, words) => browserCommandFailure(pressed, error, words ?? language),
          explainSearch:(button, notify) => explainWindowSearch(button, language, notify),
          blank:address && blank,
          selected:() => current === tab && usable(),
          ownsPage:source => allowed() && tabs.includes(tab) && tab.accepted === peer.actions && at(tab) === source,
          // Identify the writer while membership is being checked. Only
          // selected() can authorize a visit, at the time of the gesture.
          draftOwner:() => current === tab && visible && !disposed ? draftOwner(peer) : null,
          addressWait:() => say('address-wait', 'Address not opened. Press Enter again when the tabs are available.'),
          invalidAddress:() => say('address-invalid', 'Check the web address and try again.'),
          onAddress:(source, submitted) => moved(tab, source, submitted),
          onAddressEdit:() => { if (current === tab) { dismissChoice(); cancelOffer(); } },
          onAddressReady(layout) {
            if (disposed || !tabs.includes(tab)) return;
            tab.ready = true;
            blank = layout;
            finishEntry(tab);
            if (current === tab && (tab.resume || offer)) render();
          },
        });
      } else tab.view.setVisible(visible);
    }
    render();
    remember();
    alignStrip(true);
    if (moveFocus && !address) tab.button.focus({preventScroll:true});
  }

  // Either layout or membership can arrive last. Only this tab, in the
  // same access check, may take the keyboard from the pane we just opened.
  function finishEntry(tab) {
    if (!tab?.ready || tab !== current || tab.entryRevision !== revision || !usable()) return;
    tab.entryRevision = null;
    if (doc.activeElement === container && doc.hasFocus()) tab.view.focusAddress();
  }

  function session(pressed, event) {
    if (!current || !usable()) return false;
    const {action} = pressed;
    const argument = pressed.argument || {};
    const resource = String(pressed.resource ?? '').replace(/^tl:so\.tilo\.session:/, '');
    if (action === 'open-app' && resource === 'desktop:chrome' &&
        argument.app === app && argument.beside === current.key && !argument.float) {
      const tab = make();
      if (!argument.background) select(tab, true);
      else { render(); remember(); }
      return true;
    }
    const tab = action === 'focus' || action === 'close-tab'
      ? tabs.find(item => resource === 'desktop:tab:' + item.key)
      : resource === 'desktop:chrome' && tabs.find(item => item.key === argument.tab);
    if (!tab) return false;
    if (action === 'focus') select(tab);
    else if (action === 'close-tab') {
      const i = tabs.indexOf(tab);
      if (offer?.source === tab) offer = null;
      tabs.splice(i, 1);
      tab.view?.dispose();
      tab.panel.remove();
      tab.item.remove();
      if (current === tab) {
        current = null;
        const neighbor = tabs[i] || tabs[i - 1];
        select(neighbor || make(), !neighbor);
      } else select(current);
    } else if (action === 'bar-back' || action === 'bar-forward') {
      if (tab === current) visit(event, action === 'bar-back' ? -1 : 1);
    } else return false;
    return true;
  }

  function begin() {
    if (disposed || current) return;
    if (allowed() && restored(saved, app, scope)) {
      for (const row of saved.tabs) make(row);
      select(tabs.find(tab => tab.number === saved.active), false, false);
    } else select(make(), false, false);
    saved = null;
  }
  function withdraw() {
    dismissChoice();
    ++revision;
    forget();
    saved = owner = scope = blank = null;
    offer = null;
    approvedSession = null;
    for (const tab of tabs.splice(0)) {
      tab.view?.dispose();
      tab.panel.remove();
      tab.item.remove();
    }
    current = null;
    bar.hidden = true;
    again.hidden = resume.hidden = true;
    resume.textContent = '';
    label(resume, '');
    if (!disposed) changed();
  }
  let observedSession;
  async function verify() {
    dismissChoice();
    const turn = ++revision, initial = admitted(peer), session = peer.actions;
    // Membership and peer notifications can arrive in either order. Never
    // reauthorize an existing tab group for another person or workspace.
    if (owner && initial && owner !== initial) return withdraw();
    if (observedSession !== session) {
      observedSession?.retired?.removeEventListener('abort', withdraw);
      observedSession = session;
      observedSession?.retired?.addEventListener('abort', withdraw);
    }
    // A reconnect hides resourceScope until admission. The submission still
    // belongs to this actions object, but allowed() remains false until the
    // owner and membership have both been checked again. A new session,
    // even for the same person, must start with a fresh view.
    for (const tab of tabs) {
      if (!tab.accepted || tab.accepted === session) continue;
      tab.accepted = null;
      tab.visits.length = 0;
      tab.index = -1;
      tab.ready = false;
      tab.view.dispose();
      tab.view = null;
      blank = null;
      forget();
    }
    offer = null;
    approvedSession = null;
    render();
    // Hiding an already focused frame can leave it as the keyboard target.
    // Move only that focus to its named panel, never an address draft or
    // another tab. Admission does not return focus to the site.
    const active = doc.activeElement;
    if (visible && active?.matches('iframe.w-webview-frame') && current?.panel.contains(active)) {
      current.panel.focus({preventScroll:true});
    }
    if (!initial) return;
    const granted = await mayOpen().catch(() => false);
    const bound = granted && await fingerprint(initial).catch(() => null);
    if (disposed || turn !== revision || initial !== admitted(peer) || session !== peer.actions) return;
    if (granted) {
      owner = initial;
      scope = bound;
      approvedSession = session;
    } else if (owner) return withdraw();
    if (!current) begin();
    else if (!current.view) select(current, false, false);
    else { render(); remember(); }
    finishEntry(current);
  }
  // A transport can briefly return to admission even during reload. Freeze
  // the controls until the live membership is checked again. A refusal,
  // a peer change or the end of the session instead destroys every view.
  let connected = admitted(peer);
  const off = peer.subscribe?.(() => {
    if (disposed) return;
    const next = admitted(peer);
    if (peer.getSnapshot()?.phase === 'failed' || (owner && next && next !== owner)) {
      connected = null;
      withdraw();
    } else if (next !== connected || observedSession !== peer.actions) {
      connected = next;
      void verify();
    }
  });
  const changedAccess = changes => {
    if (disposed) return;
    if (changes.some(c => c?.app === 'workspace/access' && c.reason === 'refused')) withdraw();
    else if (changes.some(c => ['tilo.workspace','workspace/access','workspace/members'].includes(c?.app))) void verify();
  };
  const stop = client.onChanges?.(changedAccess);
  const stopDurable = client.onDurable?.(ev => changedAccess([ev?.record]));
  if (saved?.app !== app) begin();
  void verify();
  function setLocale(next) {
    dismissChoice();
    locale = next;
    localeMessages(win, next).then(bundle => {
      if (next === locale) { language = bundle; render(); }
    });
  }
  setLocale(locale);

  return {
    session, readings, setLocale,
    setVisible(next) {
      if (!next) { dismissChoice(); offer = null; }
      visible = next;
      root.inert = !next;
      root.hidden = !next;
      current?.view?.setVisible(next);
      if (next) render();
      else if (current) current.entryRevision = null;
    },
    focusEntry() {
      if (!current || !visible || disposed || !admitted(peer)) return;
      current.entryRevision = revision;
      finishEntry(current);
    },
    setTheme(dark) { for (const tab of tabs) tab.view?.setTheme(dark); },
    dispose() {
      disposed = true;
      stripSize.disconnect();
      list.onscroll = null;
      off?.();
      stop?.();
      stopDurable?.();
      observedSession?.retired?.removeEventListener('abort', withdraw);
      withdraw();
      root.remove();
    },
  };
}
