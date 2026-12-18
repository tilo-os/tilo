/** Presentation only. The shell owns both live app handles and their lifetime. */
import {localeMessages, localized} from '../arrival.mjs';

export const STAGE_CSS = `
.w-workbench { flex: 1 1 0%; min-height: 0; min-width: 0; display: flex; flex-direction: column; }
.w-view-return[hidden], .w-view-toggle[hidden], .w-workbench-bar [hidden], .w-workbench-content > [hidden] { display: none !important; }
.w-view-return, .w-view-toggle {
  flex: none; display: grid; place-items: center; position: relative;
  width: 40px; height: 40px; margin: 6px; border-radius: 10px;
  background: transparent; color: var(--tilo-text); border: none; cursor: pointer;
}
.w-view-return {
  width: 44px; height: 44px; margin: 4px; order: -1;
}
.w-view-return::before {
  content: ""; width: 9px; height: 9px; border-inline-start: 2px solid;
  border-block-end: 2px solid; rotate: 45deg; margin-inline-start: 4px;
}
.w-view-return:dir(rtl)::before { rotate: -45deg; }
.tilo-web-rail:has(> .w-view-toggle[hidden]) > .w-view-return { display: none; }
.w-view-toggle::before {
  content: ""; width: 16px; height: 14px; border: 1.5px solid; border-radius: 4px;
  background: linear-gradient(currentColor,currentColor) center / 1.5px 100% no-repeat;
}
.w-view-return:hover, .w-view-toggle:hover, .w-view-toggle[aria-expanded="true"] { background: var(--tilo-selected, var(--tilo-raised)); }
.w-view-toggle[data-split="true"]::after {
  content: ""; position: absolute; right: 4px; top: 4px; width: 6px; height: 6px;
  background: var(--tilo-accent); border-radius: 50%;
}
.w-workbench-bar {
  position: fixed; inset: auto; inset-block-end: 8px; inset-inline-start: 60px;
  margin: 0; box-sizing: border-box; max-height: calc(100dvh - 16px);
  max-width: calc(100vw - 16px); width: 264px; padding: 6px;
  border-radius: 16px; color: var(--tilo-text); background: var(--tilo-ground);
  border: 1px solid var(--tilo-border); box-shadow: 0 4px 12px #0001, 0 12px 36px #0002;
  font: 500 13px/1.3 "Tilo Sans", sans-serif;
  overscroll-behavior: contain;
}
.w-workbench-bar:popover-open { display: grid; gap: 3px; }
.w-workbench-bar > :is(.w-btn,.w-select) {
  min-width: 0; width: 100%; min-height: 36px; font: inherit; text-align: start;
  border-radius: 10px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
.w-workbench-bar > .w-btn {
  display: flex; justify-content: flex-start; align-items: center; gap: 10px;
  padding: 7px 11px; height: auto;
}
.w-workbench-bar > .w-btn > span {
  min-width: 0; overflow: hidden; white-space: normal; overflow-wrap: anywhere;
  display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2;
  line-height: 1.3; text-wrap: pretty;
}
.w-workbench-bar > .w-btn[aria-pressed]::before {
  content: ""; flex: none; width: 16px; height: 13px; border-radius: 4px;
  border: 1.5px solid currentColor;
  background: linear-gradient(currentColor,currentColor) center / 1.5px 100% no-repeat;
}
.w-workbench-bar > .w-primary-view::before { box-shadow: inset 6px 0 currentColor; }
.w-workbench-bar > .w-side-view::before { box-shadow: inset -6px 0 currentColor; }
.w-workbench-bar > :is(.w-primary-view,.w-side-view):dir(rtl)::before { scale: -1 1; }
.w-workbench-bar > .w-btn[aria-pressed="true"] {
  background: color-mix(in srgb, var(--tilo-accent) 12%, var(--tilo-ground));
}
.w-workbench-bar > .w-btn[aria-pressed="true"]::before { color: var(--tilo-accent); }
.w-workbench-bar > .w-btn[aria-pressed="true"]::after {
  content: ""; flex: none; margin-inline-start: auto; width: 5px; height: 10px;
  border: solid var(--tilo-accent); border-width: 0 2px 2px 0; rotate: 45deg;
  margin-inline-end: 4px; margin-block-end: 3px;
}
.w-workbench-bar > .w-select { margin-block: 3px; }
.w-workbench-bar > .w-end-split::before {
  content: ""; flex: none; width: 16px; height: 16px; rotate: 45deg;
  background: linear-gradient(currentColor,currentColor) center / 1.5px 100% no-repeat,
              linear-gradient(currentColor,currentColor) center / 100% 1.5px no-repeat;
}
@media (pointer: coarse), (max-width: 768px) {
  .w-workbench-bar > :is(.w-btn,.w-select) { min-height: 44px; font-size: 14px; }
}
@media (prefers-reduced-motion: no-preference) {
  .w-workbench-bar:popover-open {
    animation: tilo-pane-in 150ms ease-out;
  }
  /* A slow editor can spend the entire entrance waiting for its record.
     Keep the progress line stationary and reveal the actual content. */
  .w-workbench-content > .w-split-primary:not([hidden]),
  .w-split-pane:not([hidden]) > .w-split-body:not([aria-busy]) {
    animation: tilo-view-enter 190ms cubic-bezier(.2,.75,.25,1);
  }
  .w-split-primary { --enter-from: -14px; }
  .w-split-pane { --enter-from: 14px; }
  .w-workbench-content:dir(rtl) { --inline-sign: -1; }
  @keyframes tilo-view-enter {
    from { opacity: .3; translate: calc(var(--enter-from) * var(--inline-sign,1)) 0; }
  }
  @keyframes tilo-pane-in { from { opacity: 0; transform: translateX(6px); } }
}
.w-workbench-content { flex: 1 1 0%; display: flex; min-width: 0; min-height: 0; }
.w-workbench-content[data-mode="both"] .w-split-primary { flex: 0 0 var(--first); }
.w-split-body[aria-busy] > * { visibility: hidden; }
.w-split-body[aria-busy]::after {
  content: ""; position: absolute; inset: 0 0 auto; height: 2px;
  background: var(--tilo-accent, currentColor); opacity: .55;
}
@media (prefers-reduced-motion: no-preference) {
  .w-split-body[aria-busy]::after {
    animation: tilo-opening 1.1s ease-in-out 160ms infinite backwards;
  }
  @keyframes tilo-opening {
    from { opacity: 0; transform: translateX(-50%) scaleX(.08); }
    50% { opacity: .65; transform: scaleX(.45); }
    to { opacity: 0; transform: translateX(50%) scaleX(.08); }
  }
}
.w-split-resizer:focus-visible { outline: 2px solid var(--tilo-accent); outline-offset: -2px; }
@media (max-width: 768px) {
  .w-workbench-bar { inset: auto; inset-inline-end: 8px; inset-block-end: 64px; max-height: calc(100dvh - 72px); }
  .tilo-web-rail > .ts-tl-host { min-width: 0; }
}
`;

// On narrow displays switch between the two surfaces. A view can be an editor
// with an open keyboard, so two stacked half-height viewports are not enough.
export function workspaceStage({stage, rail, primary, pane, divider, open, close, locale}) {
  const doc = stage.ownerDocument;
  const win = doc.defaultView;
  // Keep enough space for document commands and a usable composer on
  // either side. The workspace rail takes some of the viewport on desktop.
  const minimum = 360, gutter = 6;
  divider.style.flexBasis = gutter + 'px';
  let available = 0, compact = true, requested = 'first', preferred = 55;
  function element(tag, cls) {
    const el = doc.createElement(tag);
    el.className = cls;
    if (tag === 'button') el.type = 'button';
    return el;
  }
  stage.classList.add('w-workbench');
  const bar = element('nav', 'w-workbench-bar');
  bar.popover = 'auto';
  const toggle = element('button', 'w-view-toggle');
  toggle.popoverTargetElement = bar;
  const back = element('button', 'w-view-return');
  rail.append(back, toggle);
  bar.ontoggle = () => {
    const shown = bar.matches(':popover-open');
    toggle.setAttribute('aria-expanded', String(shown));
    if (shown && toggle.matches(':focus-visible')) {
      (bar.querySelector('[aria-pressed="true"]') || choose).focus();
    }
  };
  const first = element('button', 'w-btn plain w-primary-view');
  const second = element('button', 'w-btn plain w-side-view');
  const both = element('button', 'w-btn plain');
  for (const button of [first, second, both]) button.append(element('span', ''));
  const choose = element('select', 'w-select');
  const hint = element('option', '');
  hint.value = '';
  hint.disabled = true;
  choose.append(hint);
  const end = element('button', 'w-btn plain w-end-split');
  bar.append(first, second, both, choose, end);
  // Leave the native picker and Tab order alone. Arrow keys cycle through
  // the available layouts, including when one disappears on rotation.
  bar.onkeydown = event => {
    if (event.target === choose || event.altKey || event.ctrlKey || event.metaKey) return;
    const buttons = [first, second, both, end].filter(button => !button.hidden);
    const index = buttons.indexOf(event.target);
    if (index < 0) return;
    const next = {Home:0, End:buttons.length - 1, ArrowDown:index + 1, ArrowUp:index - 1};
    if (!Object.hasOwn(next, event.key)) return;
    event.preventDefault();
    buttons[(next[event.key] + buttons.length) % buttons.length].focus();
  };
  const content = element('div', 'w-workbench-content');
  content.append(primary, divider, pane);
  stage.append(bar, content);
  let mode = 'first', companion = false, ratio = 55, drag = null;
  let messages, currentLocale;
  function labels() {
    const say = (key, fallback) => localized(messages, 'stage-' + key, fallback);
    bar.setAttribute('aria-label', say('navigation', 'Workspace views'));
    toggle.title = companion ? bar.getAttribute('aria-label') : say('open', 'Open beside');
    toggle.setAttribute('aria-label', toggle.title);
    toggle.dataset.split = String(companion);
    both.firstChild.textContent = say('both', 'Side by side');
    hint.textContent = companion ? say('replace', 'Replace side view') : say('open', 'Open beside');
    choose.setAttribute('aria-label', hint.textContent);
    end.textContent = end.title = say('close', 'Close side view');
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
  // A title can arrive after Back or change while the editor is hidden.
  // Updating it must never reactivate the view or push browser history.
  function sideTitle(title) {
    if (second.title === title) return;
    second.firstChild.textContent = second.title = title;
    pane.setAttribute('aria-label', title);
    if (title) toggle.setAttribute('aria-description', title);
    else toggle.removeAttribute('aria-description');
  }
  function show(next) {
    requested = companion ? next : 'first';
    render(requested === 'both' && compact ? 'second' : requested);
  }
  function render(visible) {
    if (visible !== 'both') stopDrag();
    mode = visible;
    content.dataset.mode = mode;
    back.hidden = !compact || mode !== 'second';
    primary.hidden = mode === 'second';
    pane.hidden = mode === 'first';
    divider.hidden = mode !== 'both';
    first.hidden = !companion;
    second.hidden = end.hidden = !companion;
    both.hidden = !companion || compact;
    for (const [i, button] of [first, second, both].entries()) {
      button.setAttribute('aria-pressed', String(mode === ['first', 'second', 'both'][i]));
    }
    labels();
  }
  // Browser Back on a phone returns to the live thread. Keep only a
  // transient view marker in history, never a draft or resource identifier.
  const viewId = win.crypto.getRandomValues(new Uint32Array(2)).join('-');
  function rememberSide() {
    if (!compact) return;
    const history = win.history;
    const state = history.state;
    if (state?.tiloView?.id === viewId && state.tiloView.side) return;
    history.replaceState({...state, tiloView:{id:viewId, side:false}}, '');
    history.pushState({...state, tiloView:{id:viewId, side:true}}, '');
  }
  // Hiding a pane releases browser focus. Remember the live control, never
  // its contents. Replacing a document must not keep its old editor alive.
  const lastFocus = new WeakMap();
  function rememberFocus(event) {
    const view = pane.contains(event.target) ? pane : primary;
    if (view.contains(event.target)) lastFocus.set(view, new WeakRef(event.target));
  }
  content.addEventListener('focusin', rememberFocus);
  function restoreFocus(view) {
    const target = lastFocus.get(view)?.deref();
    if (!target || view.hidden || !view.contains(target)) return;
    // Returning to a document on touch must not summon the keyboard.
    if (win.matchMedia('(pointer: coarse)').matches &&
        (target.isContentEditable || target.matches('textarea,input,select'))) return;
    target.focus({preventScroll:true});
  }
  function navigate(event) {
    if (!companion || event.state?.tiloView?.id !== viewId) return;
    const side = event.state.tiloView.side;
    const active = doc.activeElement;
    show(side ? 'both' : 'first');
    if (active === doc.body || active === back || active === toggle || (side ? primary.hidden && primary.contains(active) : pane.contains(active))) {
      restoreFocus(side ? pane : primary);
    }
  }
  win.addEventListener('popstate', navigate);
  function layoutChanged(width) {
    if (!width || width === available + gutter) return;
    stopDrag();
    const wasCompact = compact;
    available = width - gutter;
    compact = available < minimum * 2;
    if (!compact) sizePanes();
    if (wasCompact === compact) return;
    // A forced single pane is temporary. Explicitly focusing a single
    // document, including via Back, overrides the remembered split.
    if (compact && requested === 'both') {
      const activeSide = pane.contains(doc.activeElement);
      if (activeSide) rememberSide();
      render(activeSide ? 'second' : 'first');
    } else render(requested);
  }
  const observer = new win.ResizeObserver(([entry]) => layoutChanged(entry.contentRect.width));
  observer.observe(content);
  function focusView(next) {
    if (next === 'second') rememberSide();
    show(next);
    const keyboard = bar.querySelector(':focus-visible');
    bar.hidePopover();
    toggle.focus();
    if (keyboard && next !== 'both') restoreFocus(next === 'first' ? primary : pane);
  }
  // Leaving the document through the switcher consumes the same phone
  // history entry as the return button. Forward can then reopen the draft.
  back.onclick = first.onclick = () => {
    const marker = win.history.state?.tiloView;
    if (compact && mode === 'second' && marker?.id === viewId && marker.side) {
      bar.hidePopover();
      toggle.focus();
      win.history.back();
    } else focusView('first');
  };
  second.onclick = () => focusView('second');
  both.onclick = () => focusView('both');
  end.onclick = () => {
    const marker = win.history.state?.tiloView;
    close();
    bar.hidePopover();
    toggle.focus();
    if (marker?.id === viewId && marker.side) win.history.back();
  };
  choose.onchange = () => {
    const app = choose.value;
    choose.value = '';
    if (app) { open(app); bar.hidePopover(); toggle.focus(); }
  };
  divider.tabIndex = 0;
  function sizePanes() {
    const limit = Math.max(30, minimum * 100 / available);
    ratio = Math.max(limit, Math.min(100 - limit, preferred));
    primary.style.setProperty('--first', (available * ratio / 100) + 'px');
    divider.setAttribute('aria-valuemin', String(Math.round(limit)));
    divider.setAttribute('aria-valuemax', String(Math.round(100 - limit)));
    divider.setAttribute('aria-valuenow', String(Math.round(ratio)));
  }
  function resize(value) {
    if (compact) return;
    preferred = Math.max(30, Math.min(70, value));
    sizePanes();
    preferred = ratio;
  }
  divider.onkeydown = event => {
    if (drag) return;
    const step = win.getComputedStyle(content).direction === 'rtl' ? -5 : 5;
    const next = {ArrowLeft: ratio - step, ArrowRight: ratio + step, Home: 30, End: 70, Enter: 50};
    if (!Object.hasOwn(next, event.key)) return;
    event.preventDefault();
    resize(next[event.key]);
  };
  divider.ondblclick = () => resize(50);
  function escapeDrag(event) {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    stopDrag();
  }
  function stopDrag(commit = false) {
    if (!drag) return;
    const {id, frame, before} = drag;
    drag = null;
    if (frame) win.cancelAnimationFrame(frame);
    win.removeEventListener('keydown', escapeDrag, true);
    win.removeEventListener('blur', cancelDrag);
    delete divider.dataset.dragging;
    if (divider.hasPointerCapture(id)) divider.releasePointerCapture(id);
    if (!commit && preferred !== before) {
      // Preserve the preferred width even when the viewport has clamped it.
      preferred = before;
      sizePanes();
    }
  }
  function cancelDrag() { stopDrag(); }
  divider.onpointerdown = e => {
    if (e.button !== 0 || drag || mode !== 'both') return;
    divider.setPointerCapture(e.pointerId);
    const sign = win.getComputedStyle(content).direction === 'rtl' ? -1 : 1;
    drag = {id:e.pointerId, sign, start:e.clientX, initial:ratio, before:preferred, frame:0};
    divider.dataset.dragging = 'true';
    win.addEventListener('keydown', escapeDrag, true);
    win.addEventListener('blur', cancelDrag);
  };
  // Both live apps can reflow on a resize. Consume just the newest sample
  // per frame, including a final release before that frame has arrived.
  function applyDrag(x) {
    const change = (x - drag.start) * drag.sign * 100 / available;
    if (change) resize(drag.initial + change);
    else if (preferred !== drag.before) {
      preferred = drag.before;
      sizePanes();
    }
  }
  divider.onpointermove = e => {
    if (e.pointerId !== drag?.id) return;
    drag.x = e.clientX;
    if (!drag.frame) drag.frame = win.requestAnimationFrame(() => {
      drag.frame = 0;
      applyDrag(drag.x);
    });
  };
  divider.onpointerup = e => {
    if (e.pointerId !== drag?.id) return;
    applyDrag(e.clientX);
    stopDrag(true);
  };
  divider.onlostpointercapture = divider.onpointercancel = e => {
    if (e.pointerId === drag?.id) stopDrag();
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
      bar.title = name;
      first.firstChild.textContent = first.title = title;
      primary.setAttribute('aria-label', title);
      back.title = title;
      back.setAttribute('aria-label', title);
      if (activate && mode === 'second') show(compact ? 'first' : 'both');
    },
    sideTitle,
    side(title) {
      if (title) layoutChanged(content.clientWidth);
      companion = Boolean(title);
      sideTitle(title);
      if (companion) rememberSide();
      show(companion ? 'both' : 'first');
    },
    dispose() {
      stopDrag();
      back.remove();
      toggle.remove();
      observer.disconnect();
      content.removeEventListener('focusin', rememberFocus);
      win.removeEventListener('popstate', navigate);
    },
  };
}
