/** The entry this page is served under: `{base, home?, tickets?,
 * embedder?, peer?}`; `embedder` is the origin of the site that embeds the
 * page, if any, and `peer` (`'server'` | `'browser'`) is the site's default
 * peer mode. */
export async function readEntry({mode, location, fetch = globalThis.fetch}) {
  const base = new URL(mode === 'app' ? '../' : './', location.href);
  base.search = '';
  base.hash = '';
  let config = {};
  try {
    const response = await fetch(new URL('entry.json', base), {cache: 'no-cache'});
    if (response.ok) config = await response.json();
  } catch {
    // No configuration: a plain bundle's entry.
  }
  const home = typeof config.home?.host?.origin === 'string' ? config.home : null;
  const embedder = embedderOrigin(config.embedder);
  const peer = config.peer === 'server' || config.peer === 'browser' ? config.peer : null;
  return {base: base.href, ...(home ? {home} : {}),
    ...(typeof config.tickets === 'string' ? {tickets: config.tickets} : {}),
    ...(embedder ? {embedder} : {}),
    ...(peer ? {peer} : {})};
}

/** The embedding site's origin, when `value` is exactly an https origin. */
function embedderOrigin(value) {
  if (typeof value !== 'string') return null;
  try {
    const url = new URL(value);
    return url.protocol === 'https:' && url.origin === value ? value : null;
  } catch {
    return null;
  }
}
