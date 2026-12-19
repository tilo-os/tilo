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

// A window detail replaces the canvas's children, but not its address
// bar. Keep the live page in its original slot under the detail. Moving
// even an ancestor of an iframe can reload it and lose a filled form.
function coverPage(frame, fragment, ownsPage) {
  const column = frame.parentElement.parentElement;
  if (!column.matches('.w-nav-content[data-kind=canvas] > .w-col[data-k]')) return;
  const root = column.closest('.w-nav-shell');
  const next = fragment.querySelector('.w-root > .w-nav-shell');
  const canvas = next?.querySelector(':scope > .w-nav-columns > .w-nav-main > .w-nav-content[data-kind=canvas]');
  const detail = canvas?.querySelector(':scope > .w-nav-shell[data-record]:only-child');
  if (!detail && !column.dataset.coveredPage) return;
  const address = ':scope > .w-nav-columns > .w-nav-main > .w-nav-head input.w-input[data-submit][data-record]';
  const field = root?.querySelector(address);
  const incoming = next?.querySelector(address);
  const same = root?.dataset.k && root.dataset.k === next?.dataset.k &&
    root.dataset.record && root.dataset.record === next.dataset.record &&
    field?.dataset.k && field.dataset.k === incoming?.dataset.k &&
    field.dataset.record === root.dataset.record && field.dataset.record === incoming.dataset.record &&
    frame.closest('[data-record]')?.dataset.record === root.dataset.record && ownsPage?.(frame.getAttribute('src'));
  if (column.dataset.coveredPage && (!same || (detail && column.dataset.coveredPage !== detail.dataset.record))) {
    frame.remove();
    return;
  }
  if (!same || !detail?.dataset.record.startsWith(root.dataset.record + '/') ||
      !detail.querySelector('[data-a=back]') || fragment.querySelector('iframe')) return;
  // The slot has no descendants or source. On return the normal keyed
  // patch removes inert and the cover, checking the frame below as usual.
  const slot = column.cloneNode(false);
  if (!column.dataset.coveredPage) {
    const trigger = field.closest('.w-nav-head')?.querySelector('button[aria-haspopup=menu][aria-expanded=true]');
    if (trigger?.dataset.k) column.dataset.coveredTrigger = trigger.dataset.k;
  }
  column.dataset.coveredPage = detail.dataset.record;
  column.inert = true;
  retained.set(slot, column);
  canvas.prepend(slot);
}

export function prepareBrowserPage(surface, fragment, submitted, ownsPage) {
  const current = surface.querySelector('.w-webview > iframe.w-webview-frame');
  if (current && !submitted) coverPage(current, fragment, ownsPage);
  for (const frame of fragment.querySelectorAll('iframe')) {
    const url = frame.getAttribute('src');
    const help = startingAddress(frame, url);
    const sameSlot = current?.isConnected
      && current.parentElement.dataset.k === frame.parentElement?.dataset.k
      && current.closest('[data-record]')?.dataset.record === frame.closest('[data-record]')?.dataset.record
      && current.getAttribute('sandbox') === frame.getAttribute('sandbox');
    const same = sameSlot && url && current.getAttribute('src') === url;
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
      // Changing src can leave the old document interactive, e.g. on HTTP
      // 204. Retire it before the patch presents a new starting address.
      // A fragment on the same start belongs to the existing document.
      // Never infer its current location from a load event or inspect it.
      const anchor = sameSlot && url.includes('#') &&
        new URL(url).href.split('#', 1)[0] === current.src.split('#', 1)[0];
      if (!anchor) current?.remove();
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
