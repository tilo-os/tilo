// Shared by the browser shell and the hosted page (inlined by page.rs).
// Follow small line advances without queuing a scroll for each token.
export function replyMotion(pane, motion, interrupted) {
  const win = pane.ownerDocument.defaultView;
  let glide;
  function stop() {
    if (glide) win.cancelAnimationFrame(glide.frame);
    glide = null;
  }
  function advance(now) {
    const {state, position, velocity, to, time} = glide;
    if (!state.pinned || Math.abs(pane.scrollTop - state.pinTop) > 1) {
      stop();
      interrupted();
      return;
    }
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
  function follow(state, to, animate) {
    const from = pane.scrollTop;
    const height = pane.clientHeight;
    // Count only the new lines, excluding unfinished travel.
    const growth = to - (glide?.to ?? from);
    if (animate && motion.matches && growth >= 0 && growth <= Math.min(240, height * 0.6) &&
        to - from > 1 && to - from <= height && Math.abs(from - state.pinTop) <= 1) {
      if (glide) glide.to = to;
      else glide = {state, position:from, velocity:0, to, time:win.performance.now(),
        frame:win.requestAnimationFrame(advance)};
      return;
    }
    stop();
    if (to !== from) pane.scrollTop = to;
    state.pinTop = pane.scrollTop;
  }
  return {follow, stop};
}
