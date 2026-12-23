// Shared by the browser shell and the hosted page (inlined by page.rs).
// A document selection belongs to one transcript. A selection in the
// draft or another pane must not stop the reply in this one.
export function selectedReply(pane) {
  const selection = pane.ownerDocument.getSelection();
  return selection && !selection.isCollapsed &&
    (pane.contains(selection.anchorNode) || pane.contains(selection.focusNode)) ? selection : null;
}

// Follow small line advances without queuing a scroll for each token.
export function replyMotion(pane, motion, interrupted) {
  const win = pane.ownerDocument.defaultView;
  let glide, mark, markedTop;
  function stop() {
    if (glide) win.cancelAnimationFrame(glide.frame);
    glide = null;
  }
  // A drag or long press can start between two frames of the same line.
  // Leave the reader at that offset, just as if they had scrolled back.
  function reading(state) {
    if (!selectedReply(pane)) return false;
    stop();
    state.pinned = false;
    interrupted();
    return true;
  }
  function advance(now) {
    const {state, position, velocity, to, time} = glide;
    if (!state.pinned || Math.abs(pane.scrollTop - state.pinTop) > 1) {
      stop();
      interrupted();
      return;
    }
    if (reading(state)) return;
    // Solve a critically damped spring at the display cadence. Keep
    // fractional position and velocity (pixels per 24 ms) across chunks,
    // even when the browser rounds scrollTop to a pixel.
    const dt = Math.max(0, now - time) / 24;
    const decay = Math.exp(-dt);
    const distance = to - position;
    const change = (distance - velocity) * dt;
    const remaining = (distance + change) * decay;
    if (!motion.matches || remaining <= 0.5) {
      pane.scrollTop = to;
      glide = null;
    } else {
      glide.position = to - remaining;
      glide.velocity = (velocity + change) * decay;
      glide.time = now;
      pane.scrollTop = glide.position;
      glide.frame = win.requestAnimationFrame(advance);
    }
    state.pinTop = pane.scrollTop;
  }
  function follow(state, to, animate, returning = false) {
    mark = markedTop = null;
    const from = pane.scrollTop;
    if (to > from + 2 && reading(state)) return;
    const height = pane.clientHeight;
    // Count only the new lines, excluding unfinished travel.
    const growth = to - (glide?.to ?? from);
    const small = growth >= 0 && growth <= Math.min(240, height * 0.6) && to - from <= height;
    // A deliberate return may cross many screens. Keep its destination
    // live when another line arrives during the trip.
    if (animate && motion.matches && (small || returning || glide?.returning) &&
        to - from > 1 && Math.abs(from - state.pinTop) <= 1) {
      if (glide) glide.to = to;
      else glide = {state, returning, position:from, velocity:0, to, time:win.performance.now(),
        frame:win.requestAnimationFrame(advance)};
      return;
    }
    stop();
    if (to !== from) pane.scrollTop = to;
    state.pinTop = pane.scrollTop;
  }
  // Browser anchoring normally keeps a block in view. A single answer
  // paragraph can span several screens, though. Keep the text at the
  // first full line when a side pane or window changes the measure.
  function rememberLine(force = false) {
    if (!force && markedTop === pane.scrollTop && mark && pane.contains(mark.node)) return;
    mark = markedTop = null;
    const doc = pane.ownerDocument;
    const box = pane.getBoundingClientRect();
    const x = box.left + box.width / 2;
    const y = box.top + Math.min(32, box.height / 2);
    const caret = doc.caretPositionFromPoint?.(x, y);
    const range = caret ? doc.createRange() : doc.caretRangeFromPoint?.(x, y);
    if (!range) return;
    if (caret) range.setStart(caret.offsetNode, caret.offset);
    const node = range.startContainer;
    if (node.nodeType !== 3 || !pane.contains(node)) return;
    const rect = range.getBoundingClientRect();
    if (!rect.height || rect.bottom < box.top || rect.top > box.bottom) return;
    markedTop = pane.scrollTop;
    mark = {node, offset:range.startOffset, inset:rect.top - box.top};
  }
  function restoreLine() {
    if (!mark || !pane.contains(mark.node) || mark.node.length < mark.offset) return;
    const range = pane.ownerDocument.createRange();
    range.setStart(mark.node, mark.offset);
    const rect = range.getBoundingClientRect();
    if (!rect.height) return;
    const delta = rect.top - pane.getBoundingClientRect().top - mark.inset;
    if (Math.abs(delta) > 0.5) pane.scrollTop += delta;
    markedTop = pane.scrollTop;
  }
  return {follow, stop, rememberLine, restoreLine};
}
