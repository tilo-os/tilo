// A Browser resource is not permission to contact a site. Only the synchronous
// result of submitting this address may insert a frame with a source. A later
// patch can preserve a live frame in place, never reconstruct it from markup.
const retained = new WeakMap();

// The Browser puts its starting address immediately before its web view.
// The address can be many screens long. Keep its copy button beside the
// visible lines and leave room for the page even with the disclosure open.
function startingAddress(frame, url) {
  const view = frame.parentElement;
  const items = [...(view?.parentNode?.children ?? [])];
  const help = items[items.indexOf(view) - 1];
  if (!help?.matches('details.w-disclosure')) return;
  const copy = help.querySelector('[data-copy-text]');
  // A property can be plain text. Its link still belongs to this submission.
  const value = help.querySelector('.w-prop-row dd');
  const address = copy?.dataset.copyText ?? value?.textContent;
  const link = help.querySelector('a[href]');
  const safeLink = !link || (url?.startsWith('https://') && link.getAttribute('href') === url
    && link.target === '_blank' && link.relList.contains('noopener') && link.relList.contains('noreferrer'));
  if (!url || address !== url || !safeLink) {
    help.remove();
    return;
  }
  // Name the starting address even when a screen reader lists the link
  // apart from its summary. Use the localized property name, never the URL.
  const label = help.querySelector('.w-prop-row dt')?.textContent;
  if (label && link?.closest('summary')) link.ariaLabel = `${link.textContent} (${label})`;
  // The tabs and address bar can leave a much shorter pane than the viewport.
  // Bound the whole disclosure, including its summary, to half that pane.
  Object.assign(help.style, {maxBlockSize: '50%', overflowY: 'auto'});
  // Keep the fade, but give Tab the full scroll range as soon as the
  // disclosure opens. An expanding clip can strand focus below the pane.
  help.style.setProperty('--tilo-move', '0s');
  const region = copy?.closest('.w-scroll');
  if (region?.ariaLabel) copy.dataset.copyFailure = region.ariaLabel;
  if (value) Object.assign(value.style, {
    maxBlockSize: '4lh', overflowY: 'auto', textAlign: 'start', userSelect: 'all',
  });
  return help;
}

export function prepareBrowserPage(surface, fragment, submitted) {
  const current = surface.querySelector('.w-webview > iframe.w-webview-frame');
  for (const frame of fragment.querySelectorAll('iframe')) {
    const url = frame.getAttribute('src');
    const help = startingAddress(frame, url);
    const same = url && current?.isConnected && current.getAttribute('src') === url
      && current.parentElement.dataset.k === frame.parentElement?.dataset.k
      && current.closest('[data-record]')?.dataset.record === frame.closest('[data-record]')?.dataset.record
      && current.getAttribute('sandbox') === frame.getAttribute('sandbox');
    const requested = submitted && url === submitted && /^https?:\/\//.test(url)
      && frame.matches('.w-webview > iframe.w-webview-frame') && frame.hasAttribute('sandbox');
    if ((requested || help) && !URL.canParse(url)) {
      // The browser can explain a malformed host or port before navigation,
      // in its own language. Keep that feedback across unrelated redraws.
      const check = surface.ownerDocument.createElement('input');
      check.type = 'url';
      check.value = url;
      help?.remove();
      frame.parentElement.setAttribute('role', 'alert');
      frame.replaceWith(check.validationMessage);
      continue;
    }
    if (requested) {
      submitted = null;
      // Following a link doesn't change src. Explicitly submitting the start
      // again should navigate there even though the DOM patch sees no change.
      if (same) current.setAttribute('src', url);
      continue;
    }
    // Templates are inert. Strip the source before inserting or cloning any
    // subtree, even when the incoming frame appears to match the current one.
    frame.removeAttribute('src');
    if (same) {
      retained.set(frame, current);
    } else {
      help?.remove();
      frame.remove();
    }
  }
}

export function keepsBrowserPage(existing, next) {
  return retained.get(next) === existing && existing.isConnected;
}

// The Browser already opens a site like example.org as HTTPS. Complete only
// an ordinary dotted name, never search text, a local address, a port or a
// scheme. A dot in a path or query says nothing about the destination.
export function browserSiteAddress(text) {
  const site = text.trim();
  if (/[\s@\\\x00-\x1f\x7f]/.test(site)) return null;
  const [name] = site.split(/[/?#]/, 1);
  if (name.length > 253 || !/^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/i.test(name)
      || /\.(?:localhost|local|localdomain|internal|intranet|lan|home|corp|arpa|onion|test|invalid|example)$/i.test(name)) return null;
  const address = 'https://' + site;
  return URL.canParse(address) ? address : null;
}
