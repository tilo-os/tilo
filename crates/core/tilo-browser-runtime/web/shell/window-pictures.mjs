import {firstVisibleRow} from './visible-viewport.mjs';

// A layout miniature of a mounted local view. Only paint the shapes of
// visible lines and controls. Never copy text, field values, media, URLs
// or an embedded document into the shell.
function paintLayout(source, canvas) {
  const ctx = canvas.getContext('2d');
  const root = source.getBoundingClientRect();
  if (!ctx || !root.width || !root.height) return false;
  const win = source.ownerDocument.defaultView;
  const theme = win.getComputedStyle(source);
  const ground = theme.getPropertyValue('--tilo-ground').trim() || 'Canvas';
  const ink = theme.getPropertyValue('--tilo-text').trim() || theme.color;
  const accent = theme.getPropertyValue('--tilo-accent').trim() || ink;
  const sx = canvas.width / root.width, sy = canvas.height / root.height;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.fillStyle = ground;
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  const range = source.ownerDocument.createRange();
  let marks = 0, budget = 480;
  function draw(box, color, alpha, line = false) {
    const w = box.width * sx, h = box.height * sy;
    const height = line ? Math.max(1.4, h * .58) : h;
    ctx.fillStyle = color;
    ctx.globalAlpha = alpha;
    ctx.beginPath();
    ctx.roundRect((box.left - root.left) * sx, (box.top - root.top) * sy + (h - height) / 2,
      w, height, Math.min(3, height / 3));
    ctx.fill();
    marks++;
  }
  // Cull entire offscreen subtrees and bound the cost for long lists.
  function visit(node, clip) {
    if (--budget < 0) return;
    if (node.nodeType === 3) {
      if (!node.length || node.length > 4096 || !node.nodeValue.trim()) return;
      range.selectNodeContents(node);
      for (const line of range.getClientRects()) {
        if (line.top >= clip.bottom || --budget < 0) break;
        if (line.bottom > clip.top && line.width > 0) draw(line, ink, .56, true);
      }
      return;
    }
    if (node.nodeType !== 1 || node.matches('iframe,video,audio,img,canvas,object,embed,input,textarea,select,[contenteditable],[hidden]')) return;
    const style = win.getComputedStyle(node);
    // Closed details can report geometry for their unpainted popup.
    // They expose only the summary, even when the menu has many actions.
    if (node.matches('details:not([open])')) {
      const summary = node.querySelector(':scope > summary');
      if (summary && style.visibility === 'visible' && style.opacity !== '0') visit(summary, clip);
      return;
    }
    if (style.display === 'contents') {
      for (let child = node.firstChild; child && budget > 0; child = child.nextSibling) visit(child, clip);
      return;
    }
    const box = node.getBoundingClientRect();
    if (!box.width || !box.height || box.bottom <= clip.top || box.top >= clip.bottom ||
        box.right <= clip.left || box.left >= clip.right) return;
    if (style.visibility !== 'visible' || style.opacity === '0') return;
    // A single-line label is one stroke at thumbnail scale. Measuring
    // every path segment separately can starve the adjacent inspector.
    if (node.matches('.w-row-title:not(.multiline),.w-row-val,.w-row-meta')) {
      draw(box, ink, .56, true);
      return;
    }
    if (node.matches('svg,.w-icon,.w-row-icon,.w-avatar,.w-badge')) {
      draw(box, accent, .8);
      return;
    }
    if (node.matches('button,.selected,[aria-selected=true]')) draw(box, accent, .25);
    else if (style.backgroundColor !== 'rgba(0, 0, 0, 0)') draw(box, style.backgroundColor, 1);
    const clips = style.overflowY !== 'visible' || style.overflowX !== 'visible';
    if (clips) {
      ctx.save();
      ctx.beginPath();
      ctx.rect((box.left - root.left) * sx, (box.top - root.top) * sy, box.width * sx, box.height * sy);
      ctx.clip();
    }
    // A scroll nested inside a pane can be much taller than the visible
    // part of that pane. Keep the outer limits when seeking into its rows.
    const visible = clips ? {
      left: Math.max(clip.left, box.left), right: Math.min(clip.right, box.right),
      top: Math.max(clip.top, box.top), bottom: Math.min(clip.bottom, box.bottom),
    } : clip;
    if (node.matches('.w-vlist, .w-list-group[open]') && node.childElementCount > 32) {
      // Spend the drawing budget on the current page, even near row 10,000.
      // Include the partially visible row at either end. A sticky summary
      // paints above those rows even after its normal position scrolls away.
      const rows = node.children;
      const summary = rows[0].matches('summary') ? rows[0] : null;
      // The list itself can be the scrollport. Its bounds stay fixed
      // while both the first and last row move outside the visible area.
      const start = firstVisibleRow(rows, visible.top);
      const end = Math.min(rows.length, firstVisibleRow(rows, visible.bottom) + 1);
      for (let i = start; i < end && budget > 0; i++) {
        if (rows[i] !== summary) visit(rows[i], visible);
      }
      if (summary) visit(summary, visible);
    } else {
      for (let child = node.firstChild; child && budget > 0; child = child.nextSibling) visit(child, visible);
    }
    if (clips) ctx.restore();
  }
  visit(source, root);
  ctx.globalAlpha = 1;
  if (!marks) ctx.clearRect(0, 0, canvas.width, canvas.height);
  return marks > 0;
}

// The host owns the source. A matching key in app markup grants no access.
// Share one paint between the dock and overview and observe only while shown.
export function windowPictures(surface, resolve) {
  const win = surface.ownerDocument.defaultView;
  const active = new Map();
  function watch(source, key) {
    let frame, timer, last = -Infinity;
    const pictures = new Set();
    const clear = canvas => canvas.getContext('2d')?.clearRect(0, 0, canvas.width, canvas.height);
    function paint() {
      frame = null;
      last = win.performance.now();
      if (!source.isConnected || resolve(key) !== source || !source.clientWidth || !source.clientHeight) {
        pictures.forEach(clear);
        return;
      }
      const [first, ...others] = pictures;
      if (!first) return;
      const painted = paintLayout(source, first);
      for (const copy of others) {
        clear(copy);
        if (painted) copy.getContext('2d')?.drawImage(first, 0, 0);
      }
    }
    function schedule() {
      if (frame || timer) return;
      const wait = last + 100 - win.performance.now();
      if (wait > 0) timer = win.setTimeout(() => { timer = null; frame = win.requestAnimationFrame(paint); }, wait);
      else frame = win.requestAnimationFrame(paint);
    }
    const changes = new win.MutationObserver(schedule);
    changes.observe(source, {subtree:true, childList:true, characterData:true, attributes:true,
      attributeFilter:['class','hidden','aria-selected','open']});
    const size = new win.ResizeObserver(schedule);
    size.observe(source);
    source.addEventListener('scroll', schedule, true);
    return {source, pictures, schedule, clear, dispose() {
      changes.disconnect();
      size.disconnect();
      source.removeEventListener('scroll', schedule, true);
      win.clearTimeout(timer);
      win.cancelAnimationFrame(frame);
      pictures.forEach(clear);
    }};
  }
  function refresh() {
    const next = new Map();
    for (const canvas of surface.querySelectorAll('canvas[data-window-picture]')) {
      const key = canvas.dataset.windowPicture;
      if (!next.has(key)) next.set(key, new Set());
      next.get(key).add(canvas);
    }
    for (const [key, view] of active) {
      if (!next.has(key) || resolve(key) !== view.source) {
        view.dispose();
        active.delete(key);
      } else {
        for (const canvas of view.pictures) {
          if (!next.get(key).has(canvas)) { view.clear(canvas); view.pictures.delete(canvas); }
        }
      }
    }
    for (const [key, canvases] of next) {
      const source = resolve(key);
      if (!source || !source.isConnected || source === surface || source.contains(surface)) continue;
      if (!active.has(key)) active.set(key, watch(source, key));
      const view = active.get(key);
      for (const canvas of canvases) {
        if (view.pictures.has(canvas)) continue;
        view.pictures.add(canvas);
        view.schedule();
      }
    }
  }
  return {refresh, dispose() {
    for (const view of active.values()) view.dispose();
    active.clear();
  }};
}
