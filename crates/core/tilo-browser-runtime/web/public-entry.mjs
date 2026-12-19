// Public entry controls are usable before a visitor has a Tilo identity.
import {entryLinkTarget, localeMessagesSoon, localized, refusalCopy, visitorLocale} from './arrival.mjs';
import {readEntry} from './entry-config.mjs';
import {publicListings} from './public-directory.mjs';
import {mountWaitList} from './wait-list.mjs';

/**
 * Load `url` as a new page. Only the fragment differs between workspaces under
 * one entry, so that is written as a new history entry and the page loads
 * again: every workspace is admitted by a page of its own.
 */
export function loadPage(url) {
  const next = new URL(url, location.href);
  const here = new URL(location.href);
  if (next.origin === here.origin && next.pathname === here.pathname && next.search === here.search) {
    history.pushState(null, '', next.href);
    location.reload();
  } else {
    location.assign(next.href);
  }
}

export function offerInvite({waitList, messages}) {
  const form = document.getElementById('arrival-invite');
  const toggle = document.getElementById('arrival-invite-toggle');
  const field = document.getElementById('arrival-invite-link');
  const problem = document.getElementById('arrival-invite-error');
  if (!form || !toggle || !field || !problem) return;
  const say = (key, english, args) => localized(messages, key, english, args);
  // The link that lets someone in, an invitation or a pairing from a device
  // of theirs: behind a small toggle beside the wait list; shown where it is
  // the only way in.
  toggle.textContent = say('arrival-invite-toggle', 'Have an invite link?');
  field.placeholder = say('arrival-invite-placeholder', 'Paste an invite or pairing link');
  field.setAttribute('aria-label', say('arrival-invite-link', 'Invite or pairing link'));
  form.querySelector('button').textContent = say('arrival-invite-open', 'Open');
  form.hidden = waitList;
  toggle.addEventListener('click', () => {
    form.hidden = !form.hidden;
    toggle.setAttribute('aria-expanded', String(!form.hidden));
    if (!form.hidden) field.focus();
  });
  form.addEventListener('submit', event => {
    event.preventDefault();
    const target = entryLinkTarget(field.value);
    problem.textContent = target ? '' : say('arrival-invite-not-a-link', 'That isn’t an invite or pairing link. Paste the whole link.');
    if (target) loadPage(target);
  });
}

export async function offerFront({fetch = globalThis.fetch} = {}) {
  const root = document.documentElement;
  if (!('firstScreenHold' in root.dataset)) return false;
  try {
    const {home} = await readEntry({mode: 'desktop', location, fetch});
    if (!home?.admission) return false;
    const listing = (await publicListings(home.host.origin, {fetch}))
      .find(listed => home.admission.includes(`/directory/${encodeURIComponent(listed.workspace)}/`));
    if (!listing?.invitationOnly || !listing.waitList) return false;
    const language = visitorLocale();
    const messages = await localeMessagesSoon(1000, globalThis, language);
    // The runtime got there first: the entry it showed stands.
    if (root.dataset.arrival === 'stopped' || root.dataset.arrival === 'done') return false;
    const copy = refusalCopy({waitList: true, messages});
    document.getElementById('arrival-refusal-heading').textContent = copy.heading;
    document.getElementById('arrival-refusal-body').textContent = copy.body;
    document.getElementById('status').textContent = `${copy.heading}. ${copy.body}`;
    root.dataset.refusal = 'wait-list';
    root.dataset.front = '';
    offerWaitList({workspace: home, contact: listing.waitList.contact, mail: listing.waitList.mail, messages, language});
    offerInvite({waitList: true, messages});
    return {messages};
  } catch (error) {
    // The site's entry comes as before, once the runtime asked it.
    console.warn('the site’s entry was not read ahead of the runtime:', error?.message ?? error);
    return false;
  }
}

/** The entry's wait list (wait-list.mjs): an email field that leaves
 * the address at the host's entry, where it stands once it took it, this
 * browser's way to take it off again, and where questions go (`contact`).
 * An entry that mails (`mail`) sends links back to this page: one that
 * confirms the address (`?wait-list-confirm=`) or takes it off
 * (`?wait-list-remove=`), done here and taken out of the address bar. */
export function offerWaitList({workspace, contact, mail, messages, language}) {
  const form = document.getElementById('arrival-wait');
  const elements = {form, submit: form?.querySelector('button')};
  for (const [name, id] of [['email', 'arrival-wait-email'], ['done', 'arrival-wait-done'], ['againLine', 'arrival-wait-again-line'],
    ['againPrompt', 'arrival-wait-again-prompt'], ['again', 'arrival-wait-again'], ['change', 'arrival-wait-change'],
    ['leave', 'arrival-wait-leave'], ['note', 'arrival-wait-note'], ['contact', 'arrival-wait-contact']]) {
    elements[name] = document.getElementById(id);
  }
  if (Object.values(elements).some(element => !element)) return;
  const url = new URL(location.href);
  const arrival = {confirm: url.searchParams.get('wait-list-confirm'), remove: url.searchParams.get('wait-list-remove')};
  if (arrival.confirm || arrival.remove) {
    url.searchParams.delete('wait-list-confirm');
    url.searchParams.delete('wait-list-remove');
    history.replaceState(history.state, '', url);
  }
  mountWaitList({elements, root: document.documentElement, workspace, contact, mail,
    arrival: arrival.confirm || arrival.remove ? arrival : null, messages, language});
}

// Only a browser with no saved device can stop at the public directory.
// If storage is unavailable or the directory is slow, let admission decide.
async function publicVisit() {
  if (!('firstScreenHold' in document.documentElement.dataset)) return false;
  if (new URLSearchParams(location.search).get('peer') === 'browser') return false;
  try {
    if (localStorage.getItem('tilo-web-peer') === 'browser') return false;
  } catch { /* no storage */ }
  try {
    if ((await indexedDB.databases()).length) return false;
    const signal = AbortSignal.timeout(1500);
    return offerFront({fetch: (url, options) => fetch(url, {...options, signal})});
  } catch {
    return false;
  }
}

export async function startDesktop() {
  const start = async signInRequested => {
    const {startEntryPage} = await import('./entry-page.mjs');
    await startEntryPage({mode: 'desktop', signInRequested});
  };
  const front = await publicVisit();
  if (!front) return start(false);

  const root = document.documentElement.dataset;
  const open = document.getElementById('arrival-sign-in-open');
  const note = document.getElementById('arrival-sign-in-note');
  open.textContent = localized(front.messages, 'arrival-sign-in-open', 'Sign in');
  open.addEventListener('click', async () => {
    open.disabled = true;
    open.textContent += '…';
    try {
      await start(true);
    } catch (error) {
      note.textContent = localized(front.messages, 'arrival-failed-disconnected',
        'This browser isn’t connected to the workspace. Changes are kept on this device. Reload the page to connect again.');
      open.textContent = localized(front.messages, 'arrival-retry', 'Try again');
      open.addEventListener('click', () => location.reload(), {once: true});
      console.error(error);
    } finally {
      open.disabled = false;
    }
  }, {once: true});
  root.entry = 'refused';
  root.arrival = 'stopped';
}
