// Rows stand in order down a vertical list. Accept a live children
// collection as well as the keyed rows used for in_view reports.
export function firstVisibleRow(rows, top, sliver = 0) {
  let low = 0, high = rows.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (rows[mid].getBoundingClientRect().bottom - sliver > top) high = mid;
    else low = mid + 1;
  }
  return low;
}

// On phones a keyboard can pan and shorten the visual viewport while
// layout, including dvh, still extends under it. Share one measurement
// between the first draft, docked apps and their fixed overlays.
export function followVisibleViewport(win) {
  const viewport = win?.visualViewport;
  if (!viewport) return () => {};
  const style = win.document.documentElement.style;
  let frame = 0, lastHeight = 0;
  function clear() {
    style.removeProperty('--tilo-visible-height');
    style.removeProperty('--tilo-visible-top');
  }
  function measure() {
    frame = 0;
    // Pinch zoom magnifies the existing layout. Reflowing it while
    // zoomed would move the content out from under the person's fingers.
    if (viewport.scale !== 1 || viewport.height <= 0) return;
    const height = Math.round(viewport.height);
    if (height >= win.innerHeight - 1) {
      lastHeight = 0;
      clear();
      return;
    }
    // Shrinking a textarea clips the bottom lines without scrolling the
    // caret. Follow the end only if it was in view before the resize.
    const field = win.document.activeElement;
    const bottom = height !== lastHeight && field?.tagName === 'TEXTAREA' &&
      field.selectionStart === field.value.length &&
      field.scrollHeight <= field.scrollTop + field.clientHeight + 1 && field.scrollHeight;
    lastHeight = height;
    const top = Math.max(0, Math.min(Math.round(viewport.offsetTop), win.innerHeight - height));
    style.setProperty('--tilo-visible-height', height + 'px');
    style.setProperty('--tilo-visible-top', top + 'px');
    if (bottom) field.scrollTop = bottom;
  }
  function schedule() {
    if (!frame) frame = win.requestAnimationFrame(measure);
  }
  viewport.addEventListener('resize', schedule);
  viewport.addEventListener('scroll', schedule);
  win.addEventListener('resize', schedule);
  measure();
  return () => {
    viewport.removeEventListener('resize', schedule);
    viewport.removeEventListener('scroll', schedule);
    win.removeEventListener('resize', schedule);
    if (frame) win.cancelAnimationFrame(frame);
    clear();
  };
}

// A split, a side panel or a keyboard can rewrap a focused draft without
// changing the visual viewport. Track the field itself, independently of
// the conversation's scroll position. A native caret can leave the last
// few pixels of bottom padding out of view.
export function followDraftEnd(field, {fitWidth, reveal, pane} = {}) {
  const doc = field.ownerDocument;
  // A keyboard can hide an edit in the middle of a long question.
  // Follow the selection inside the field, leaving the surrounding chat
  // still. The last line has its own end and padding rule below.
  const releaseCaret = field.createValueRange && followPaneFocus(field, field, () => true);
  let width, height, atEnd;
  const rememberEnd = () => {
    atEnd = field.scrollHeight - field.clientHeight - field.scrollTop <= 12;
  };
  field.addEventListener('scroll', rememberEnd, {passive:true});
  const bounds = new doc.defaultView.ResizeObserver(() => {
    if (doc.activeElement !== field) return;
    if (width !== field.clientWidth) fitWidth?.(field);
    if (atEnd && (width !== field.clientWidth || height > field.clientHeight) &&
        field.selectionStart === field.value.length) {
      field.scrollTop = field.scrollHeight;
    }
    width = field.clientWidth;
    height = field.clientHeight;
    rememberEnd();
    reveal?.();
  });
  bounds.observe(field);
  if (pane) {
    bounds.observe(field.parentElement);
    bounds.observe(pane);
  }
  function release() {
    releaseCaret?.();
    bounds.disconnect();
    field.removeEventListener('scroll', rememberEnd);
    field.removeEventListener('blur', release);
  }
  field.addEventListener('blur', release);
  return release;
}

// A document grows with its text. Its viewport is the surrounding page,
// so revealing the entire editor can move the insertion line off screen.
function caretLine(field) {
  const doc = field.ownerDocument;
  if (field.isContentEditable) {
    const selection = doc.getSelection();
    if (!selection?.focusNode || !field.contains(selection.focusNode)) return;
    const range = doc.createRange();
    range.setStart(selection.focusNode, selection.focusOffset);
    range.collapse(true);
    return range.getBoundingClientRect();
  }
  if (field.tagName !== 'TEXTAREA') return;
  const end = field.selectionDirection === 'backward' ? field.selectionStart : field.selectionEnd;
  if (field.createValueRange) {
    const range = field.createValueRange(end, end);
    try { return range.getBoundingClientRect(); }
    finally { range.disconnect(); }
  }
  // Older engines expose no text coordinates inside a textarea. Only
  // the last line of a fitted field has a known position without them.
  if (!field.hasAttribute('data-autogrow') || end !== field.textLength || !end ||
      field.scrollHeight > field.clientHeight + 1) return;
  const style = doc.defaultView.getComputedStyle(field);
  const box = field.getBoundingClientRect(), scale = box.height / field.offsetHeight;
  const height = parseFloat(style.lineHeight) * scale;
  const bottom = box.bottom - (parseFloat(style.paddingBottom) + parseFloat(style.borderBottomWidth)) * scale;
  return {top:bottom - height, bottom, height};
}

export function followPaneFocus(field, pane, current) {
  const doc = field.ownerDocument;
  const editor = field.tagName === 'TEXTAREA' || field.isContentEditable;
  const events = new AbortController();
  const {signal} = events;
  let width, height, wrap, seen = false, composing = false;
  function measure(layout) {
    if (doc.activeElement !== field || !doc.hasFocus() || !current() || composing ||
        field.closest('[hidden],[inert],[aria-hidden=true]') || (doc.defaultView.visualViewport?.scale ?? 1) !== 1) {
      seen = false;
      return;
    }
    const resized = width !== pane.clientWidth || height !== pane.clientHeight || wrap !== field.clientWidth;
    // Reflow can generate scroll and selection events *before* ResizeObserver.
    // Don't overwrite the observation from the old viewport in that gap.
    if (resized && !layout) return;
    width = pane.clientWidth;
    height = pane.clientHeight;
    wrap = field.clientWidth;
    const follow = resized && seen;
    seen = false;
    // Record the field dimensions even at the end. Moving the caret
    // back into the text can happen without another layout pass.
    if (field === pane && field.selectionStart === field.textLength) return;
    const caret = editor ? caretLine(field) : field.getBoundingClientRect();
    if (!caret?.height || !height) return;
    const view = pane.getBoundingClientRect(), scale = view.height / pane.offsetHeight;
    if (!scale || caret.height > height * scale) return;
    const top = view.top + pane.clientTop * scale;
    const bottom = top + height * scale;
    seen = caret.top >= top - scale && caret.bottom <= bottom + scale;
    if (!follow || seen) return;
    const gap = Math.min(4 * scale, (height * scale - caret.height) / 2);
    const delta = caret.top < top ? caret.top - top - gap : caret.bottom - bottom + gap;
    pane.scrollBy({top:delta / scale, behavior:'instant'});
  }
  const bounds = new doc.defaultView.ResizeObserver(() => measure(true));
  bounds.observe(pane);
  bounds.observe(field);
  function remember() { measure(false); }
  pane.addEventListener('scroll', remember, {signal, passive:true});
  if (editor) {
    doc.addEventListener('selectionchange', remember, {signal});
    field.addEventListener('compositionstart', () => { composing = true; seen = false; }, {signal});
    field.addEventListener('compositionend', () => { composing = false; remember(); }, {signal});
  }
  field.addEventListener('blur', release, {signal});
  function release() {
    events.abort();
    bounds.disconnect();
  }
  return release;
}
