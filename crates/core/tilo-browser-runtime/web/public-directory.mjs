// The host's public directory and wait list need no device key or desktop.
export class HostAdmissionError extends Error {
  /** `entry`: what the entry said beside its refusal: `{waitList, contact}`
   * from a workspace taking people by invitation that keeps a wait list. */
  constructor(code, message, retryAfter = null, entry = null) {
    super(message);
    this.name = 'HostAdmissionError';
    this.code = code;
    this.retryAfter = retryAfter;
    this.entry = entry;
  }
}

export function admissionEntry(workspace) {
  if (!workspace?.admission) throw new HostAdmissionError('invitation-only', `${workspace?.name ?? 'This workspace'} needs an invitation`);
  return workspace.admission;
}

/**
 * The public workspaces the server at `origin` lists in its directory
 * (`<origin>/peer/v1/directory`, `DirectoryPage`): each as
 * `{workspace, name, entry, invitationOnly, waitList}`, its `entry` the
 * address of its own entry. Whether a workspace lets anyone in, and the wait
 * list an invitation-only one offers (`{contact, mail}`), as its entry would
 * answer, before anyone asks it. Rejects when the directory is not read.
 */
export async function publicListings(origin, {fetch = globalThis.fetch} = {}) {
  const directory = new URL('/peer/v1/directory', origin).href;
  const response = await fetch(directory, {method: 'POST', credentials: 'omit'});
  if (!response.ok) throw new Error(`the directory answered ${response.status}`);
  const page = await response.json();
  return (Array.isArray(page?.workspaces) ? page.workspaces : [])
    .filter(listed => typeof listed?.workspace === 'string' && typeof listed?.entry === 'string')
    .map(listed => ({
      workspace: listed.workspace,
      name: typeof listed.name === 'string' && listed.name ? listed.name : null,
      entry: new URL(listed.entry, directory).href,
      invitationOnly: listed.invitationOnly === true,
      waitList: listed.waitList && typeof listed.waitList === 'object'
        ? {contact: typeof listed.waitList.contact === 'string' && listed.waitList.contact ? listed.waitList.contact : null,
          mail: listed.waitList.mail === true}
        : null,
    }));
}

/** Why the entry kept no address, by its `code`: the cases an entry page says. */
const WAIT_CODES = new Set(['invalid-email', 'invalid-secret', 'too-many', 'wait-list-full', 'no-wait-list']);

/** Where this browser keeps what it left on hosts' wait lists: per entry
 * origin, the address and the secret that takes it off again. */
const WAIT_LISTINGS = 'tilo-wait-listings';

const readListings = store => {
  try { return JSON.parse(store?.getItem(WAIT_LISTINGS) ?? '{}') ?? {}; } catch { return {}; }
};

const writeListings = (store, listings) => {
  try {
    if (Object.keys(listings).length) store?.setItem(WAIT_LISTINGS, JSON.stringify(listings));
    else store?.removeItem(WAIT_LISTINGS);
  } catch {
    // Storage refused (private mode, full): the address stays listed, and
    // the contact the entry names still takes it off.
  }
};

/** The entry `POST`ed to, as JSON, without credentials; `HostAdmissionError`
 * `unavailable` when it cannot be reached. */
async function postToEntry(fetch, url, body, what) {
  try {
    return await fetch(url, {method: 'POST', headers: {'content-type': 'application/json'}, body: JSON.stringify(body), credentials: 'omit'});
  } catch (error) {
    throw new HostAdmissionError('unavailable', `${what}: ${error?.message ?? error}`);
  }
}

async function entryRefusal(response, what) {
  const reply = await response.json().catch(() => ({}));
  const retry = Number(response.headers.get('retry-after'));
  const code = WAIT_CODES.has(reply.code) ? reply.code : 'unavailable';
  return new HostAdmissionError(code, reply.error ?? `${what}: HTTP ${response.status}`,
    Number.isFinite(retry) && retry > 0 ? retry : null);
}

/**
 * Leave `email` at `workspace`'s entry, to be invited at (`POST
 * <admission>wait-list`), in the reader's `language`: a workspace taking people
 * by invitation keeps it for whoever may invite. An entry that mails sends a
 * link that confirms it, and lists it only then. The secret the entry hands
 * back, which takes the address off again (`leaveWaitList`), is kept in
 * `storage` for that entry. Resolves to `{email, mail}`: the address as the
 * entry keeps it (as typed, trimmed), and whether it mailed a link to
 * confirm; rejects with `HostAdmissionError` code `invalid-email`,
 * `too-many` (with `retryAfter`), `wait-list-full`, `no-wait-list` or
 * `unavailable`.
 */
export async function leaveOnWaitList({workspace, email, language = globalThis.navigator?.language ?? '',
  fetch = globalThis.fetch, storage = globalThis.localStorage}) {
  const entry = new URL('wait-list', admissionEntry(workspace));
  const response = await postToEntry(fetch, entry, {email: String(email ?? ''), language: String(language)}, 'wait list');
  if (!response.ok) throw await entryRefusal(response, 'wait list');
  const reply = await response.json().catch(() => ({}));
  if (typeof reply.email !== 'string') throw new HostAdmissionError('unavailable', 'wait list: the entry named no address');
  const mail = reply.mail === true;
  if (typeof reply.removal === 'string' && SECRET.test(reply.removal)) {
    writeListings(storage, {...readListings(storage), [entry.origin]: {email: reply.email, secret: reply.removal, mail}});
  }
  return {email: reply.email, mail};
}

/** A wait-list secret, as the entry hands it out and its links carry it. */
const SECRET = /^[0-9a-f]{64}$/;

/** What this browser left on `workspace`'s wait list and can take off
 * again: `{email, pending}` (`pending`: the entry mailed a link to confirm
 * it, not known to be opened yet), or `null`. */
export function waitListing(workspace, storage = globalThis.localStorage) {
  if (!workspace?.admission) return null;
  const kept = readListings(storage)[new URL(workspace.admission).origin];
  return typeof kept?.email === 'string' && typeof kept?.secret === 'string' ? {email: kept.email, pending: kept.mail === true && kept.confirmed !== true} : null;
}

const forgetListing = (storage, origin) => {
  const now = readListings(storage);
  delete now[origin];
  writeListings(storage, now);
};

/**
 * Take an address off `workspace`'s wait list (`POST
 * <admission>wait-list/remove`): the one this browser left, or the one
 * whose removal link carried `secret`; this browser's listing is forgotten
 * either way. The entry answers alike whether or not it still listed the
 * address, so this resolves either way; it rejects with
 * `HostAdmissionError` code `too-many` (with `retryAfter`) or
 * `unavailable`, and keeps the secret to try again. A secret the entry
 * calls none is forgotten.
 */
export async function leaveWaitList({workspace, secret = null, fetch = globalThis.fetch, storage = globalThis.localStorage}) {
  const entry = new URL('wait-list/remove', admissionEntry(workspace));
  const sent = secret ?? readListings(storage)[entry.origin]?.secret;
  if (typeof sent !== 'string' || !SECRET.test(sent)) {
    if (secret === null) return;
    throw new HostAdmissionError('invalid-secret', 'leaving the wait list: the link carries no secret');
  }
  const response = await postToEntry(fetch, entry, {secret: sent}, 'leaving the wait list');
  const refusal = response.ok ? null : await entryRefusal(response, 'leaving the wait list');
  if (!refusal || refusal.code === 'invalid-secret' || refusal.code === 'no-wait-list') {
    forgetListing(storage, entry.origin);
    return;
  }
  throw refusal;
}

/**
 * Confirm the address whose confirmation link carried `token` (`POST
 * <admission>wait-list/confirm`): whether the entry still had it waiting
 * (`false`: it was taken off, or not confirmed within two days). Rejects
 * with `HostAdmissionError` as `leaveWaitList` does.
 */
export async function confirmWaitList({workspace, token, fetch = globalThis.fetch, storage = globalThis.localStorage}) {
  const entry = new URL('wait-list/confirm', admissionEntry(workspace));
  if (typeof token !== 'string' || !SECRET.test(token)) return false;
  const response = await postToEntry(fetch, entry, {token}, 'confirming the wait list');
  if (!response.ok) {
    const refusal = await entryRefusal(response, 'confirming the wait list');
    if (refusal.code === 'invalid-secret') return false;
    throw refusal;
  }
  const reply = await response.json().catch(() => ({}));
  const listings = readListings(storage);
  if (reply.confirmed === true && listings[entry.origin]) {
    // This browser left it: it no longer waits to be confirmed.
    writeListings(storage, {...listings, [entry.origin]: {...listings[entry.origin], confirmed: true}});
  }
  return reply.confirmed === true;
}

/**
 * Where what this browser left on `workspace`'s wait list stands (`POST
 * <admission>wait-list/status`): `pending` (to be confirmed), `listed`,
 * `invited` or `gone` (then forgotten here); `null` when nothing is kept
 * here or the entry cannot say now.
 */
export async function waitListStatus({workspace, fetch = globalThis.fetch, storage = globalThis.localStorage}) {
  const entry = new URL('wait-list/status', admissionEntry(workspace));
  const kept = readListings(storage)[entry.origin];
  if (typeof kept?.secret !== 'string') return null;
  let response;
  try {
    response = await postToEntry(fetch, entry, {secret: kept.secret}, 'the wait list');
  } catch {
    return null;
  }
  if (!response.ok) return null;
  const {status} = await response.json().catch(() => ({}));
  if (!['pending', 'listed', 'invited', 'gone'].includes(status)) return null;
  if (status === 'gone') forgetListing(storage, entry.origin);
  return status;
}
