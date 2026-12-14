/** Page shares offered in a workspace. The shell keeps its current app mounted
 * while a person watches, so leaving returns to exactly the view they had. */
import {localeMessages, localized} from '../arrival.mjs';
import {shownName} from '../person.mjs';
import {pageCanvas} from './page-canvas.mjs';

export const SHARED_PAGES_CSS = `
.w-split-stage[hidden], .w-live-pages[hidden], .w-live-pages [hidden], .w-live-page[hidden] { display: none !important; }
.w-live-pages { flex: none; min-width: 0; }
.w-live-context { display: flex; flex-direction: column; min-width: 0; }
.w-live-context select { min-width: 0; width: 100%; max-width: 48ch; }
.w-live-caption { color: var(--tilo-text-dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.w-live-pages button { flex: none; }
@media (max-width: 460px) {
  .w-live-pages { gap: 4px; padding-inline: 8px; }
  .w-live-pages .w-btn { padding-inline: 8px; }
  .w-live-caption { white-space: normal; overflow-wrap: anywhere; }
}
@media (pointer: coarse) {
  .w-live-pages button, .w-live-pages select, .w-live-wait button { min-height: 40px; }
}
.w-live-page {
  flex: 1 1 0%; min-width: 0; min-height: 0; display: grid; place-items: center;
  grid-template: minmax(0, 1fr) / minmax(0, 1fr);
  overflow: hidden; background: var(--tilo-ground); color: var(--tilo-text);
}
.w-live-page canvas { display: block; pointer-events: none; }
.w-live-page.w-live-actual { overflow: auto; overscroll-behavior: contain; place-items: safe center; }
.w-live-wait { display: flex; align-items: center; justify-content: center; padding: 16px; gap: 8px; flex-wrap: wrap; }
.w-live-wait[hidden], .w-live-page canvas[hidden] { display: none !important; }
.w-live-words { position: absolute; clip-path: inset(50%); width: 1px; height: 1px; overflow: hidden; white-space: pre-line; }
`;

/** One subscription belongs to one workspace connection. All user actions
 * here are local to that viewer, including Escape and leaving the live view. */
export function sharedPages({container, local, client, locale, notify}) {
  const remote = client.peer?.windows;
  if (!remote?.onPages) return null;
  const doc = container.ownerDocument;
  const compact = doc.defaultView.matchMedia('(max-width: 460px)');
  const element = (kind, style) => {
    const node = doc.createElement(kind);
    node.className = style;
    return node;
  };
  const bar = element('header', 'w-split-header w-live-pages');
  const heading = element('div', 'w-live-context');
  const name = element('span', 'w-split-title');
  const choice = element('select', 'w-select w-split-title');
  const caption = element('span', 'w-text role-caption w-live-caption');
  const actions = element('div', 'w-split-actions');
  const button = element('button', 'w-btn secondary');
  const zoom = element('button', 'w-btn plain w-live-size');
  button.type = 'button';
  zoom.type = 'button';
  zoom.hidden = true;
  heading.append(name, choice, caption);
  actions.append(button, zoom);
  bar.append(heading, actions);
  const stage = element('section', 'w-live-page');
  const canvas = element('canvas', '');
  canvas.setAttribute('aria-hidden', 'true');
  const words = element('div', 'w-live-words');
  words.setAttribute('role', 'document');
  const pending = element('div', 'w-live-wait');
  pending.setAttribute('role', 'status');
  const notice = element('span', '');
  const retry = element('button', 'w-btn secondary');
  retry.type = 'button';
  pending.append(notice, retry);
  stage.append(canvas, words, pending);
  bar.hidden = stage.hidden = true;
  container.insertBefore(bar, local);
  container.appendChild(stage);

  let available = [];
  let active;
  let messages;
  let disposed = false;
  let timer;
  let loading;
  let choices;
  const say = (id, fallback, args) => localized(messages, 'window-page-' + id, fallback, args);
  const key = row => JSON.stringify([row.host, row.tab, row.app, row.sharer]);
  const selected = () => available.find(row => key(row) === choice.value) || available[0];

  function refresh() {
    if (disposed) return;
    bar.hidden = !available.length;
    if (bar.hidden) {
      choices = undefined;
      choice.replaceChildren();
      name.textContent = heading.title = words.textContent = '';
      words.removeAttribute('aria-label');
      return;
    }
    const keep = selected();
    const presenters = new Map(client.onlineMembers().map(member => [member.publisher, member]));
    const titles = new Map();
    for (const offer of available) {
      const member = presenters.get(offer.host);
      const person = shownName(member?.label) || shownName(offer.name);
      const device = shownName(member?.device);
      const mine = offer.sharer && offer.sharer === client.peer.userPublicKey;
      const source = person && device && person !== device && !mine ? `${person} · ${device}` : device || person;
      const title = !source ? say('offered', 'Shared Browser')
        : active && compact.matches ? source : say('from', 'Browser from { $name }', {name: source});
      if (!titles.has(title)) titles.set(title, []);
      titles.get(title).push(key(offer));
    }
    // Number only windows the presenter and device name cannot distinguish.
    const labels = new Map();
    for (const [title, ids] of titles) {
      ids.forEach((id, index) => labels.set(id, ids.length > 1 ? `${title} · ${index + 1}` : title));
    }
    const pick = !active && available.length > 1;
    choice.hidden = !pick;
    name.hidden = pick;
    // A presence update such as a pointer move must not reset an open picker.
    const revision = pick && JSON.stringify([...labels]);
    if (pick && choices !== revision) {
      choices = revision;
      choice.setAttribute('aria-label', say('choose', 'Choose a shared page'));
      choice.replaceChildren(...available.map(offer => {
        const option = doc.createElement('option');
        option.textContent = labels.get(key(offer));
        option.value = key(offer);
        return option;
      }));
      choice.value = key(keep);
    }
    const shown = labels.get(key(active?.offer || keep));
    name.textContent = heading.title = shown;
    // A long device name can truncate. The read-only state always stays visible.
    const actual = stage.classList.contains('w-live-actual');
    caption.textContent = !active ? say('description', 'Follow along as they scroll (view only)')
      : !pending.hidden ? say('connecting', 'Connecting…')
      : actual ? say('panning', 'Pan on this device (view only)')
      : say('watching', 'Live view (read-only)');
    button.title = active ? say('leave', 'Leave live view') : say('watch', 'Watch live');
    button.textContent = active && compact.matches ? say('back', 'Back to app') : button.title;
    zoom.textContent = actual ? say('fit', 'Fit') : '100%';
    zoom.title = actual ? say('fit-label', 'Fit the entire shared view')
      : say('actual-label', 'Show at original size on this device');
    zoom.setAttribute('aria-label', zoom.title);
    words.setAttribute('aria-label', shown);
    notice.textContent = retry.hidden ? say('waiting', 'Waiting for the shared page…')
      : say('late', 'The shared page hasn’t arrived.');
    retry.textContent = say('retry', 'Try again');
  }

  function sizeChanged(mode) {
    zoom.hidden = !mode;
    stage.classList.toggle('w-live-actual', mode === 'actual');
    if (mode === 'actual') {
      stage.tabIndex = 0;
    } else {
      stage.removeAttribute('tabindex');
      stage.scrollTo(0, 0);
    }
    if (active) refresh();
  }

  function leave(reason = 'left') {
    if (!active) return;
    const previous = active;
    active = undefined;
    clearTimeout(timer);
    timer = undefined;
    previous.end?.();
    previous.paint?.dispose();
    stage.hidden = true;
    local.hidden = false;
    refresh();
    if (reason === 'ended') notify(say('ended', 'Page sharing ended.'));
    if (reason === 'disconnected') notify(say('disconnected', 'Lost connection to the shared page.'));
    if (reason === 'failed') notify(say('failed', 'This shared page could not be shown.'));
  }

  function waiting() {
    canvas.hidden = true;
    pending.hidden = false;
    if (timer != null) return;
    retry.hidden = true;
    timer = setTimeout(() => {
      retry.hidden = false;
      refresh();
    }, 10000);
    refresh();
  }

  function watch(offer) {
    if (!offer || disposed) return;
    leave();
    const watching = {offer};
    active = watching;
    try {
      watching.paint = pageCanvas(canvas, words, sizeChanged);
      local.hidden = true;
      stage.hidden = false;
      waiting();
      watching.end = remote.watch({
        ...offer,
        width: Math.max(1, stage.clientWidth), height: Math.max(1, stage.clientHeight),
        onPage(frame, bytesOf) {
          if (active !== watching) return;
          watching.paint.receive(frame, bytesOf);
          if (!frame) { waiting(); return; }
          clearTimeout(timer);
          timer = undefined;
          const first = !pending.hidden;
          pending.hidden = true;
          canvas.hidden = false;
          if (first) refresh();
        },
        onEnd(reason) { if (active === watching) leave(reason); },
      });
    } catch { if (active === watching) leave('failed'); }
  }

  button.addEventListener('click', () => active ? leave() : watch(selected()));
  zoom.addEventListener('click', () => active?.paint.toggleSize());
  choice.addEventListener('change', refresh);
  retry.addEventListener('click', () => watch(active?.offer));
  const stopOffers = remote.onPages(offers => {
    available = offers;
    if (active && !available.some(row => key(row) === key(active.offer))) leave('ended');
    if (available.length) loading ??= localeMessages(globalThis, locale).then(bundle => {
      messages = bundle;
      refresh();
    });
    refresh();
  });
  const stopNames = client.onPresence(() => { if (available.length) refresh(); });
  const hidden = () => { if (doc.hidden) leave(); };
  doc.addEventListener('visibilitychange', hidden);
  compact.addEventListener('change', refresh);
  return {
    leave,
    get watching() { return Boolean(active); },
    dispose() {
      disposed = true;
      doc.removeEventListener('visibilitychange', hidden);
      compact.removeEventListener('change', refresh);
      stopOffers();
      stopNames();
      leave();
      bar.remove();
      stage.remove();
    },
  };
}
