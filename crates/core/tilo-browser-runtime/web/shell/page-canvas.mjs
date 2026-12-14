/** Browser's display list in a web shell. The wasm viewer owns the layers, scroll
 * offsets and image bytes. This canvas consumes only clipped paint operations.
 * There is no second browsing context and no input path back to the owner. */

function ink([r, g, b, a]) {
  return `rgba(${r},${g},${b},${a / 255})`;
}

function rounded(ctx, width, height, radius) {
  ctx.beginPath();
  if (radius > 0) ctx.roundRect(0, 0, width, height, radius);
  else ctx.rect(0, 0, width, height);
}

function border(ctx, {w, h}, {radius, widths, colors}) {
  const [top, right, bottom, left] = widths;
  const edges = [[0, 0, w, top], [w - right, 0, right, h], [0, h - bottom, w, bottom], [0, 0, left, h]];
  rounded(ctx, w, h, radius);
  ctx.clip();
  if (top > 0 && widths.every(size => size === top) && colors.every(color => ink(color) === ink(colors[0]))) {
    ctx.strokeStyle = ink(colors[0]);
    ctx.lineWidth = top * 2;
    ctx.stroke();
    return;
  }
  for (let side = 0; side < 4; ++side) {
    if (widths[side] <= 0) continue;
    ctx.fillStyle = ink(colors[side]);
    ctx.fillRect(...edges[side]);
  }
}

function line(ctx, {w, h}, {text, color, size, family, italic, weight, align}) {
  if (size <= 0) return;
  // The generic family and field alignment come from the same paint model
  // as on a native device. Never interpret the sender's CSS or page markup.
  ctx.font = `${italic ? 'italic' : 'normal'} ${Math.min(1000, Math.max(1, weight))} ${Math.min(2048, size)}px ${family}`;
  ctx.fillStyle = ink(color);
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';
  const measured = ctx.measureText(text).width;
  // Keep line breaks in the positions the owner sees. An input's box gives
  // the whole space for its answer, so never stretch it to fill the field.
  const scale = measured > 0 ? Math.max(0.5, Math.min(align === 'line' ? 1.25 : 1, w / measured)) : 1;
  const spare = w - measured * scale;
  ctx.translate(align === 'end' ? spare : align === 'center' ? spare / 2 : 0, h / 2);
  ctx.scale(scale, 1);
  ctx.fillText(text, 0, 0);
}

function vector(ctx, {w, h}, {view, shapes}) {
  if (!(view.w > 0 && view.h > 0)) return;
  const scale = Math.min(w / view.w, h / view.h);
  ctx.translate((w - view.w * scale) / 2, (h - view.h * scale) / 2);
  ctx.scale(scale, scale);
  ctx.translate(-view.x, -view.y);
  for (const shape of shapes) {
    let path;
    try { path = new Path2D(shape.path); } catch { continue; }
    if (shape.fill) {
      ctx.fillStyle = ink(shape.fill);
      ctx.fill(path, shape.even_odd ? 'evenodd' : 'nonzero');
    }
    if (shape.stroke && shape.stroke_width > 0) {
      ctx.strokeStyle = ink(shape.stroke);
      ctx.lineWidth = shape.stroke_width;
      ctx.stroke(path);
    }
  }
}

/** Scale the received viewport locally. The viewer never changes the
 * dimensions of the presenter's page. */
function paintPage(canvas, frame, images, fit) {
  const ctx = canvas.getContext('2d');
  const {x: width, y: height} = frame.viewport;
  const scale = Math.min(fit * (globalThis.devicePixelRatio || 1), 4096 / width, 4096 / height);
  const w = Math.max(1, Math.round(width * scale));
  const h = Math.max(1, Math.round(height * scale));
  if (canvas.width !== w) canvas.width = w;
  if (canvas.height !== h) canvas.height = h;
  canvas.style.width = `${width * fit}px`;
  canvas.style.height = `${height * fit}px`;
  ctx.resetTransform();
  ctx.clearRect(0, 0, w, h);
  ctx.scale(canvas.width / width, canvas.height / height);
  ctx.fillStyle = ink(frame.background);
  ctx.fillRect(0, 0, width, height);
  for (const [rect, clip, opacity, mark] of frame.items) {
    ctx.save();
    ctx.globalAlpha = opacity;
    ctx.beginPath();
    ctx.rect(clip.x, clip.y, clip.w, clip.h);
    ctx.clip();
    ctx.translate(rect.x, rect.y);
    switch (mark.kind) {
      case 'fill':
        ctx.fillStyle = ink(mark.color);
        rounded(ctx, rect.w, rect.h, mark.radius);
        ctx.fill();
        break;
      case 'border': border(ctx, rect, mark); break;
      case 'text': line(ctx, rect, mark); break;
      case 'vector': vector(ctx, rect, mark); break;
      case 'image': {
        const image = images.get(mark.hash)?.bitmap;
        if (image) ctx.drawImage(image, 0, 0, rect.w, rect.h);
        break;
      }
    }
    ctx.restore();
  }
}

/** The canvas and its accompanying accessible document share a lifetime.
 * One viewer never paints a late image of another viewer's page. */
export function pageCanvas(canvas, accessible, onSize) {
  const images = new Map();
  const stage = canvas.parentNode;
  let current;
  let redraw;
  let mode;
  const sizeMode = next => {
    if (mode === next) return;
    mode = next;
    onSize(mode);
  };
  const draw = () => {
    redraw = undefined;
    if (!current) return;
    const {x, y} = current.viewport;
    const fit = Math.min(stage.clientWidth / x, stage.clientHeight / y);
    if (!(fit > 0)) return;
    sizeMode(fit < 1 ? mode || 'fit' : null);
    paintPage(canvas, current, images, mode === 'actual' ? 1 : fit);
  };
  const schedule = () => {
    if (current && redraw == null) redraw = requestAnimationFrame(draw);
  };
  const size = new ResizeObserver(schedule);
  size.observe(stage);

  function toggleSize() {
    if (!current || !mode) return;
    sizeMode(mode === 'actual' ? 'fit' : 'actual');
    draw();
  }

  function clear() {
    current = undefined;
    if (redraw != null) cancelAnimationFrame(redraw);
    redraw = undefined;
    for (const image of images.values()) image.bitmap?.close();
    images.clear();
    canvas.width = canvas.height = 0;
    accessible.textContent = '';
    sizeMode(null);
  }

  function receive(frame, bytesOf) {
    if (!frame) { clear(); return; }
    current = frame;
    const text = [];
    const wanted = new Map();
    for (const [rect, , , mark] of frame.items) {
      if (mark.kind === 'text') text.push(mark.text);
      if (mark.kind === 'image') wanted.set(mark.hash, rect);
    }
    const words = text.join('\n');
    if (accessible.textContent !== words) accessible.textContent = words;
    for (const [hash, image] of images) {
      if (wanted.has(hash)) continue;
      image.bitmap?.close();
      images.delete(hash);
    }

    // Only the bounded viewer's digest-checked bytes can be present. Limit
    // decoded image sizes too, and retire everything outside the viewport.
    let remaining = 16 * 1024 * 1024;
    for (const image of images.values()) remaining -= image.pixels;
    for (const [hash, {w, h}] of wanted) {
      if (images.has(hash) || remaining <= 0) continue;
      const bytes = bytesOf(hash);
      if (!bytes?.byteLength) continue;
      const fit = Math.min(2, 4096 / w, 4096 / h, Math.sqrt(remaining / (w * h)));
      const resizeWidth = Math.max(1, Math.floor(w * fit));
      const resizeHeight = Math.max(1, Math.floor(h * fit));
      const entry = {pixels: resizeWidth * resizeHeight};
      if (entry.pixels > remaining) continue;
      remaining -= entry.pixels;
      images.set(hash, entry);
      createImageBitmap(new Blob([bytes]), {resizeWidth, resizeHeight}).then(bitmap => {
        if (images.get(hash) !== entry) { bitmap.close(); return; }
        entry.bitmap = bitmap;
        schedule();
      }, () => { /* an unsupported image leaves its own box unpainted */ });
    }
    draw();
  }

  return {receive, toggleSize, dispose() { size.disconnect(); clear(); }};
}
