// One invocation on the authenticated workspace peer. Follow its receipt without
// retaining protected input or reissuing a write after an interrupted reply.
const pending = new Set(['accepted', 'progress', 'item']);
const unavailable = message => Object.assign(new Error(message), {code: 'unanswered'});
export const ACTION_TIMEOUT_MS = 85_000;

// Only the native bridge holds an analysis wait. A page's JSON options cannot
// turn a retryable ticket into a private call.
export const analysisFull = Symbol();
// Only an explicit owner readback or upload shares the review's private
// invocation checks. Ordinary status and sync keep their existing route.
export const analysisTarget = (target, strictOwner = false) => target?.provider === 'so.tilo.assistant' &&
  target.address?.resource === 'assistant.context' &&
  (target.address.action === 'analysis-offer' || target.address.action === 'analyze-once' ||
    (strictOwner && (target.address.action === 'status' || target.address.action === 'sync')));

const snapshotFields = new Map([['snapshot-options', null], ['snapshot-context', 'lookup'], ['assess', 'snapshot']]);
export function snapshotField(target) {
  if (target?.provider !== 'tilo.initiative' || target.address?.resource !== 'proposals') return undefined;
  return snapshotFields.get(target.address.action);
}

// A page action's JSON options cannot opt into a private native wait. The peer uses
// the same once/observe route but never creates a ticket or accepts a supplied id.
const privateWait = Symbol();
export const releaseWhen = options => options?.[privateWait];

export async function settledAction(peer, target, args, options = {}, transient) {
  const person = peer.userPublicKey;
  const workspace = peer.workspace;
  const sent = peer.actions.once(target, args, transient?.until ? {[privateWait]: transient.until} : options);
  args = null;
  let reply = await sent;
  const invocation = options?.invocation ?? reply?.invocation;
  const deadline = Date.now() + ACTION_TIMEOUT_MS;
  for (;;) {
    if ((transient && !transient.current()) || person !== peer.userPublicKey || workspace !== peer.workspace || !invocation ||
        reply?.invocation !== invocation) throw unavailable('The session changed before the reply arrived.');
    if (!pending.has(reply.state)) return reply;
    const remaining = deadline - Date.now();
    if (remaining <= 0 || typeof peer.actions.observe !== 'function') return reply;
    const before = Date.now();
    reply = await peer.actions.observe(invocation, {waitMs: Math.min(remaining, 10_000),
      ...(transient ? {strict: true} : {}), ...(options?.[analysisFull] ? {[analysisFull]: true} : {})});
    if (options?.[analysisFull] && (!transient.current() || reply?.invocation !== invocation)) {
      throw unavailable('The session changed before the reply arrived.');
    }
    if (pending.has(reply?.state) && Date.now() - before < 100) {
      await new Promise(resolve => setTimeout(resolve, 200));
    }
  }
}

export function typedAction(peer, app, id, action, args, options) {
  if (id != null && (typeof id !== 'string' || !/^root-[a-z0-9-]+(?:\/[a-zA-Z0-9_-]+)*$/.test(id))) {
    throw Object.assign(new Error('The item address is invalid.'), {code: 'invalid_argument'});
  }
  const resource = id == null ? `tl:${app}` : `tl:${app}:${id}`;
  return settledAction(peer, {provider: app, address: {resource, action}}, args, options);
}

// Resolve the package's actual declared root. A package's root action alias can
// be used for creation, but the read of a collection refers to the root itself.
export async function rootId(peer, app, kind) {
  const resourceKind = `tl.${app}.${kind}`;
  const prefix = `tl:${app}:`;
  const workspace = peer.workspace;
  const person = peer.userPublicKey;
  const page = await peer.actions.catalogue({provider: app, resource_name: resourceKind, max_results: 128});
  if (workspace !== peer.workspace || person !== peer.userPublicKey) throw unavailable('The workspace changed.');
  const ids = new Set();
  for (const row of page?.rows ?? []) {
    const address = row?.action?.address;
    if (address?.action !== 'read' || !address.resource?.startsWith(prefix)) continue;
    // A built-in package's provider-scoped page leaves the provider token
    // empty (tilolang-workspace Opened::page). Only inherit the requested
    // provider when the app, kind and full resource address agree.
    const scoped = row.provider === '' && row.app_id === app &&
      row.resource?.kind === resourceKind && row.resource.id === address.resource;
    if ((!scoped && row.provider !== app) || (row.app_id && row.app_id !== app) ||
        (row.resource?.kind && row.resource.kind !== resourceKind) ||
        (row.resource?.id && row.resource.id !== address.resource) ||
        (row.action.resource_kind && row.action.resource_kind !== resourceKind)) continue;
    const id = address.resource.slice(prefix.length);
    if (/^root-[a-z0-9-]+$/.test(id)) ids.add(id);
  }
  if (ids.size !== 1) throw unavailable('The workspace did not identify one readable root.');
  return ids.values().next().value;
}
