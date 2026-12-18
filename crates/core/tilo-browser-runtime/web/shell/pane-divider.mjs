// Both the browser workspace and a hosted app keep live views mounted
// while the reader trades space between them. Width excludes the gutter.
export function paneDivider(divider, {minimum, initial, apply}) {
  const win = divider.ownerDocument.defaultView;
  let preferred, ratio, drag, available = 0;
  divider.tabIndex = 0;
  function sizePanes() {
    const limit = Math.max(30, minimum * 100 / available);
    ratio = Math.max(limit, Math.min(100 - limit, preferred ?? initial(available)));
    apply(available * ratio / 100);
    divider.setAttribute('aria-valuemin', String(Math.round(limit)));
    divider.setAttribute('aria-valuemax', String(Math.round(100 - limit)));
    divider.setAttribute('aria-valuenow', String(Math.round(ratio)));
  }
  function resize(value) {
    if (!available) return;
    preferred = Math.max(30, Math.min(70, value));
    sizePanes();
    preferred = ratio;
  }
  divider.onkeydown = event => {
    if (drag) return;
    const step = win.getComputedStyle(divider).direction === 'rtl' ? -5 : 5;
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
    if (e.button !== 0 || drag || !available || divider.hidden) return;
    divider.setPointerCapture(e.pointerId);
    const sign = win.getComputedStyle(divider).direction === 'rtl' ? -1 : 1;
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
  return {
    stopDrag,
    layout(width) {
      stopDrag();
      available = width;
      if (available) sizePanes();
    },
  };
}
