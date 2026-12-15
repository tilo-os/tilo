/** Presentation only. The shell owns both live app handles and their lifetime. */
import {localeMessages, localized} from '../arrival.mjs';

export const STAGE_CSS = `
.w-workbench { flex: 1 1 0%; min-height: 0; min-width: 0; display: flex; flex-direction: column; }
.w-workbench-bar [hidden], .w-workbench-content > [hidden] { display: none !important; }
.w-workbench-bar {
  display: flex; align-items: center; gap: 8px; padding: 6px 12px; min-width: 0;
  color: var(--tilo-text); background: var(--tilo-sidebar, var(--tilo-ground));
  border-bottom: 1px solid var(--tilo-border); font: 500 13px/1.3 "Tilo Sans", sans-serif;
}
.w-workbench-name { flex: none; max-width: 22%; color: var(--tilo-text-dim); }
.w-workbench-name, .w-workbench-bar button, .w-workbench-bar select {
  min-width: 0; text-overflow: ellipsis; white-space: nowrap; overflow: hidden;
}
.w-workbench-bar button { flex: 0 1 auto; max-width: 34%; }
.w-workbench-bar button[aria-pressed="true"] { background: var(--tilo-selection, var(--tilo-raised)); }
.w-workbench-bar select { margin-inline-start: auto; width: auto; max-width: 35%; }
.w-workbench-bar .w-end-split { flex: none; width: 32px; }
.w-workbench-content { flex: 1 1 0%; display: flex; min-width: 0; min-height: 0; }
.w-workbench-content .w-split-pane { flex: 1 1 0%; min-width: 0; }
.w-workbench-content .w-split-primary { flex: 1 1 0%; }
.w-workbench-content[data-mode="both"] .w-split-primary { flex: 0 0 calc(var(--first) - 3px); }
.w-split-resizer:focus-visible { outline: 2px solid var(--tilo-accent); outline-offset: -2px; }
@media (max-width: 900px) {
  .w-workbench-name { display: none; }
  .w-workbench-bar { padding: 5px 6px; gap: 4px; }
  .w-workbench-content .w-split-pane { width: 100%; }
}
`;

// On narrow displays switch between the two surfaces. A view can be an editor
// with an open keyboard, so two stacked half-height viewports are not enough.
export function workspaceStage({stage, primary, pane, divider, open, close, locale}) {
  const doc = stage.ownerDocument;
  const narrow = doc.defaultView.matchMedia('(max-width: 900px)');
  function element(tag, cls) {
    const el = doc.createElement(tag);
    el.className = cls;
    if (tag === 'button') el.type = 'button';
    return el;
  }
  stage.classList.add('w-workbench');
  const bar = element('nav', 'w-workbench-bar');
  const workspace = element('span', 'w-workbench-name');
  const first = element('button', 'w-btn plain small');
  const second = element('button', 'w-btn plain small');
  const both = element('button', 'w-btn plain small');
  const choose = element('select', 'w-select');
  const hint = element('option', '');
  hint.value = '';
  hint.disabled = true;
  choose.append(hint);
  const end = element('button', 'w-btn plain small w-end-split');
  end.textContent = '×';
  bar.append(workspace, first, second, both, choose, end);
  const content = element('div', 'w-workbench-content');
  content.append(primary, divider, pane);
  stage.append(bar, content);
  let mode = 'first', companion = false, ratio = 55, drag = null;
  let messages, currentLocale;
  function labels() {
    const say = (key, fallback) => localized(messages, 'stage-' + key, fallback);
    bar.setAttribute('aria-label', say('navigation', 'Workspace views'));
    both.textContent = say('both', 'Side by side');
    hint.textContent = companion ? say('replace', 'Replace side view') : say('open', 'Open beside');
    choose.setAttribute('aria-label', hint.textContent);
    end.title = say('close', 'Close side view');
    end.setAttribute('aria-label', end.title);
    divider.setAttribute('aria-label', say('resize', 'Resize views'));
  }
  function setLocale(language) {
    currentLocale = language;
    localeMessages(globalThis, language).then(bundle => {
      if (currentLocale !== language) return;
      messages = bundle;
      labels();
    });
  }
  function show(next) {
    mode = !companion ? 'first' : next === 'both' && narrow.matches ? 'second' : next;
    content.dataset.mode = mode;
    primary.hidden = mode === 'second';
    pane.hidden = mode === 'first';
    divider.hidden = mode !== 'both';
    first.disabled = !companion;
    second.hidden = end.hidden = !companion;
    both.hidden = !companion || narrow.matches;
    for (const [i, button] of [first, second, both].entries()) {
      button.setAttribute('aria-pressed', String(mode === ['first', 'second', 'both'][i]));
    }
    labels();
  }
  function layoutChanged() {
    if (mode === 'both') show('first');
    else show(mode);
  }
  narrow.addEventListener('change', layoutChanged);
  first.onclick = () => show('first');
  second.onclick = () => show('second');
  both.onclick = () => show('both');
  end.onclick = () => { close(); choose.focus(); };
  choose.onchange = () => {
    const app = choose.value;
    choose.value = '';
    if (app) open(app);
  };
  divider.tabIndex = 0;
  divider.setAttribute('aria-valuemin', '30');
  divider.setAttribute('aria-valuemax', '70');
  function resize(value) {
    ratio = Math.max(30, Math.min(70, value));
    content.style.setProperty('--first', ratio + '%');
    divider.setAttribute('aria-valuenow', String(Math.round(ratio)));
  }
  resize(ratio);
  divider.onkeydown = event => {
    const next = {ArrowLeft: ratio - 5, ArrowRight: ratio + 5, Home: 30, End: 70, Enter: 50};
    if (!Object.hasOwn(next, event.key)) return;
    event.preventDefault();
    resize(next[event.key]);
  };
  divider.ondblclick = () => resize(50);
  divider.onpointerdown = e => {
    if (e.button !== 0 || drag !== null) return;
    divider.setPointerCapture(e.pointerId);
    drag = e.pointerId;
    divider.dataset.dragging = 'true';
  };
  divider.onpointermove = e => {
    if (e.pointerId !== drag) return;
    const rect = content.getBoundingClientRect();
    if (rect.width) resize((e.clientX - rect.left) * 100 / rect.width);
  };
  divider.onlostpointercapture = divider.onpointercancel = divider.onpointerup = e => {
    if (drag === e.pointerId) {
      drag = null;
      delete divider.dataset.dragging;
    }
  };
  setLocale(locale);
  show('first');
  return {
    setLocale,
    unavailable(container) {
      const message = element('p', 'w-empty');
      message.setAttribute('role', 'status');
      message.textContent = localized(messages, 'stage-unavailable', 'This item is unavailable. Check your access or try again.');
      container.replaceChildren(message);
    },
    apps(items) {
      choose.replaceChildren(hint);
      for (const {name, key} of [...items].sort((a, b) => a.name.localeCompare(b.name))) {
        const option = element('option', '');
        option.value = key;
        option.textContent = name;
        choose.append(option);
      }
      choose.value = '';
      choose.disabled = items.length === 0;
    },
    current(name, title, activate = true) {
      workspace.textContent = workspace.title = name;
      first.textContent = first.title = title;
      primary.setAttribute('aria-label', title);
      if (activate && mode === 'second') show(narrow.matches ? 'first' : 'both');
    },
    side(title) {
      companion = Boolean(title);
      second.textContent = second.title = title;
      pane.setAttribute('aria-label', title);
      show(companion ? 'both' : 'first');
    },
    dispose() { narrow.removeEventListener('change', layoutChanged); },
  };
}
