// A Browser resource is not permission to contact a site. Only the synchronous
// result of submitting this address may insert a frame with a source. A later
// patch can preserve a live frame in place, never reconstruct it from markup.
const retained = new WeakMap();

export function prepareBrowserPage(surface, fragment, submitted) {
  const current = surface.querySelector('.w-webview > iframe.w-webview-frame');
  for (const frame of fragment.querySelectorAll('iframe')) {
    const url = frame.getAttribute('src');
    if (submitted && url === submitted && /^https?:\/\//.test(url)
        && frame.matches('.w-webview > iframe.w-webview-frame') && frame.hasAttribute('sandbox')) {
      submitted = null;
      continue;
    }
    // Templates are inert. Strip the source before inserting or cloning any
    // subtree, even when the incoming frame appears to match the current one.
    frame.removeAttribute('src');
    if (url && current?.isConnected && current.getAttribute('src') === url
        && current.parentElement.dataset.k === frame.parentElement?.dataset.k
        && current.closest('[data-record]')?.dataset.record === frame.closest('[data-record]')?.dataset.record
        && current.getAttribute('sandbox') === frame.getAttribute('sandbox')) {
      retained.set(frame, current);
    } else {
      frame.remove();
    }
  }
}

export function keepsBrowserPage(existing, next) {
  return retained.get(next) === existing && existing.isConnected;
}
