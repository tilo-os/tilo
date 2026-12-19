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
  let glide;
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
  return {follow, stop};
}
