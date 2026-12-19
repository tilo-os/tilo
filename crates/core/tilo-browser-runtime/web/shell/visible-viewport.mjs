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
    bounds.disconnect();
    field.removeEventListener('scroll', rememberEnd);
    field.removeEventListener('blur', release);
  }
  field.addEventListener('blur', release);
  return release;
}
