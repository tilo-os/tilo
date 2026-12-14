// TiloLive's ChatMessage reader expects a page of messages for one direct
// conversation. Ask Chat for that Direct as the signed-in person. No scan of the
// workspace, read of another client's drafts or local copy of messages is needed.
import {typedAction} from './native-actions.mjs';

const APP = 'so.tilo.chat';
const PROVIDER = 'record:so.tilo.chat:';
const MESSAGES = 'chat.messages';
const ITEM = 'chat.messages/messages/';
const failure = (code, message) => Object.assign(new Error(message), {code});
const unavailable = () => failure('unavailable', 'Chat did not return the requested conversation.');
const missing = () => failure('unknown_resource', 'This conversation or message is unavailable.');
const text = v => typeof v === 'string' && v.length > 0;
// Keep only a cursor before the visible tail, scoped to this admitted peer.
// Each refresh still checks the Direct's members and fetches its messages anew.
const recent = new WeakMap();

// Only advertise what this projection supports. In particular, omitting post
// makes Swift carry a selected quotation in the body, preserving the exact text.
export function nativeChatRows() {
  return [{
    provider: PROVIDER, address: {resource: MESSAGES, action: 'read'}, resource_kind: MESSAGES,
    params: ['where', 'fields', 'pageSize'].map(name => ({name})),
  }];
}

// A Swift ChatConversation.direct uses two sorted members. Older clients sent
// both as strings. Never trust the incoming key to tell us who is signed in or
// on whose behalf an agent is acting.
function recipientIn(channel, person) {
  if (typeof channel !== 'string' || !channel.startsWith('direct:')) throw missing();
  let pair;
  try { pair = JSON.parse(channel.slice('direct:'.length)); } catch { throw missing(); }
  if (!Array.isArray(pair) || pair.length !== 2) throw missing();
  if (pair.every(text)) {
    if (!pair.includes(person)) throw missing();
    const id = pair.find(member => member !== person);
    if (id) return {agent: {id, person}};
    throw missing();
  }
  if (pair.some(member => !member || Object.keys(member).length !== 1)) throw missing();
  const mine = pair.findIndex(member => member.person === person);
  if (mine < 0) throw missing();
  const other = pair[1 - mine];
  if (text(other.agent)) return {agent: {id: other.agent, person}};
  if (text(other.person)) return {person: other.person};
  throw missing();
}

function destination(to, person) {
  if (!Array.isArray(to) || to.length !== 1 || !text(to[0]?.id)) throw missing();
  const {kind, id} = to[0];
  if (kind === 'agent') return {agent: {id, person}};
  if (kind === 'person') return {person: id};
  if (kind === 'conversation') return recipientIn(id, person);
  throw missing();
}

// putFinish returns a bare content hash, optionally with the workspace's
// sealed-content key. Never forward a local path, URL or arbitrary file fields.
function uploadedFile(file) {
  const invalid = () => failure('invalid_argument', 'This attachment cannot be sent.');
  if (!text(file?.name) || !file.name.trim() || !text(file.blob) ||
      !/^[a-fA-F0-9]{64}(?:\.[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048])?$/.test(file.blob)) throw invalid();
  const content = 'tilo.content:' + file.blob;
  if (file.kind === 'image') {
    if (![file.w, file.h].every(dimension => Number.isSafeInteger(dimension) && dimension > 0)) throw invalid();
    // The image's w and h are pixels. With size omitted, Chat obtains the
    // byte length from its workspace's blob reader and the media from the name.
    return {name: file.name, content};
  }
  if (file.kind !== 'file' || !Number.isSafeInteger(file.size) || file.size < 0) throw invalid();
  return {name: file.name, content, size: file.size};
}

function resourceId(result, kind) {
  const value = result.output?.value;
  if (value === null && !result.output?.resources?.length) return null;
  if (value?.app !== APP || value.kind !== `tl.${APP}.${kind}` || !text(value.id)) throw unavailable();
  return value.id;
}

function memberOf(projected) {
  return projected?.actor?.member;
}

function inDirect(member, person, who) {
  if (!member || Object.keys(member).length !== 1) return false;
  return member.person === person || (who.person ? member.person === who.person :
    member.agent?.id === who.agent.id && member.agent.person === person);
}

// The body of a collection row is only an excerpt when it is long. A
// nested collection in that row has only its count. Fetch the full message
// for visible rows with either, after checking the conversation's readers.
async function messageRow(call, channel, row, person, who) {
  const id = row?.id;
  if (!text(id) || row.kind !== `tl.${APP}.Message` || !row.fields) throw unavailable();
  const item = ITEM + encodeURIComponent(channel) + '/' + encodeURIComponent(id);
  // A scheduled instruction is written by its shortcut for the person. Swift
  // uses it to identify the reply; the instruction itself isn't chat content.
  const automation = row.created?.who?.actor?.automation;
  if (text(automation) && memberOf(row.created.owner)?.person === person) {
    const ts = Date.parse(row.created.at) / 1000;
    if (!Number.isFinite(ts)) throw unavailable();
    return {item, channel, author: {bot: automation}, ts, text: '', cause: {key: automation}};
  }
  if (row.fields.body?.truncated || row.fields.attachments?.count || row.fields.parts?.count) {
    row = (await call(id, 'read', {})).output?.value;
    if (row?.id !== id || row.kind !== `tl.${APP}.Message` || !row.fields) throw unavailable();
  }
  const by = memberOf(row.created?.who);
  if (!inDirect(by, person, who)) throw missing();
  const author = by.agent ? {agent: by.agent.id} : {person: by.person};
  const ts = Date.parse(row.created.at) / 1000;
  const {body, reply_to, parts, attachments} = row.fields;
  if (!Number.isFinite(ts) || typeof body !== 'string') throw unavailable();
  if ((attachments?.count && !Array.isArray(attachments.items)) || (parts?.count && !Array.isArray(parts.items))) {
    throw unavailable();
  }
  const files = (attachments?.items ?? []).map(({fields}) => {
    if (!text(fields?.name) || !text(fields.blob)) throw unavailable();
    const kind = typeof fields.media === 'string' && fields.media.startsWith('image/') ? 'image' : 'file';
    return {kind, name: fields.name, size: fields.size, blob: fields.blob.replace(/^tilo-blob:\/\//, '')};
  });
  const lines = (parts?.items ?? []).map(({fields}) => {
    if (typeof fields?.body !== 'string') throw unavailable();
    return fields.body;
  });
  // Swift treats the last path component as the message key. Keep the
  // conversation on the path too, so reopening a file checks its membership.
  return {
    item,
    channel, author, ts, text: [body, ...lines].filter(Boolean).join('\n'), attachments: files,
    ...(text(reply_to?.id) ? {answers: encodeURIComponent(reply_to.id), parent: encodeURIComponent(reply_to.id)} : {}),
  };
}

async function readMessages(peer, call, person, channel, size, single) {
  const who = recipientIn(channel, person);
  let result = await call(null, 'conversation_with', {who});
  const direct = resourceId(result, 'Direct');
  if (!direct) {
    if (single) throw missing();
    return answer(result, {messages: []});
  }
  // Chat pages in collection order (oldest first), TiloLive asks for the
  // newest N, in reverse order. Bound retained rows to the requested tail.
  const key = JSON.stringify([peer.workspace, person, direct, size]);
  const cached = single ? null : recent.get(peer);
  let start = cached?.key === key ? cached.after : undefined;
  let after = start;
  const tail = [], seen = new Set();
  for (;;) {
    if (after) seen.add(after);
    try {
      result = await call(direct, 'read', {field: 'messages', limit: 200, ...(after ? {after} : {})});
    } catch (error) {
      if (start && recent.get(peer) === cached) recent.delete(peer);
      throw error;
    }
    const conversation = result.output?.value;
    if (conversation?.kind !== `tl.${APP}.Direct` || conversation.id !== direct || !conversation.fields) throw unavailable();
    const {people, messages} = conversation.fields;
    if (!Array.isArray(people?.items)) throw unavailable();
    const members = people.items.map(memberOf);
    if (members.length !== 2 || people.count !== 2 || !members.some(m => m?.person === person)
      || members.some(m => !inDirect(m, person, who))
      || !members.some(m => m?.person !== person)) throw missing();
    if (!Array.isArray(messages?.items) || messages.items.some(row => !text(row?.id))) throw unavailable();
    if (single) {
      const row = messages.items.find(r => r.id === single);
      if (row) return answer(result, await messageRow(call, channel, row, person, who));
    } else {
      tail.push(...messages.items);
      if (tail.length > size + 1) tail.splice(0, tail.length - size - 1);
    }
    if (messages.next != null) {
      if (!text(messages.next) || !messages.items.length || seen.has(messages.next)) throw unavailable();
      after = messages.next;
      continue;
    }
    // A deletion may have shortened the visible tail. Re-read the earlier page
    // rather than silently dropping the message which has just scrolled in.
    if (!start || tail.length >= size) break;
    if (recent.get(peer) === cached) recent.delete(peer);
    tail.length = 0;
    seen.clear();
    start = after = undefined;
  }
  if (single) throw missing();
  if (tail.length > size) {
    const before = tail.shift();
    if (text(before.item)) recent.set(peer, {key, after: before.item});
  }
  const messages = [];
  for (const row of tail.reverse()) messages.push(await messageRow(call, channel, row, person, who));
  return answer(result, {messages});
}

function answer(receipt, value) {
  return {...receipt, output: {value, resources: receipt.output?.resources ?? []}};
}

/** Return null for other providers and other Chat actions. */
export async function nativeChatAction(peer, target, args, options) {
  if (![APP, PROVIDER].includes(target?.provider)) return null;
  const {resource, action} = target?.address ?? {};
  const send = resource === 'chat.workspace' && action === 'send';
  const item = typeof resource === 'string' && resource.startsWith(ITEM);
  if (!send && !(action === 'read' && (resource === MESSAGES || item))) return null;
  const {userPublicKey: person, workspace} = peer;
  const check = () => {
    if (!text(person) || !text(workspace) || person !== peer.userPublicKey || workspace !== peer.workspace) throw unavailable();
  };
  check();
  async function call(id, verb, fields, opts) {
    check();
    if (options?.signal?.aborted) throw failure('cancelled', 'The request was cancelled.');
    const result = await typedAction(peer, APP, id, verb, fields, opts);
    check();
    if (result?.state !== 'succeeded') {
      throw failure(result?.error?.code ?? result?.state ?? 'unavailable',
        result?.error?.message ?? result?.message ?? 'Chat did not finish the request.');
    }
    return result;
  }
  if (send) {
    const who = destination(args?.to, person);
    const body = args?.text;
    const files = args?.attached ?? [];
    if (typeof body !== 'string' || !Array.isArray(files) || (!body.trim() && !files.length)) {
      throw failure('invalid_argument', 'Type a message first.');
    }
    const attachments = Array.from(files, uploadedFile);
    // write_to and send_with_files also consume files waiting in a draft.
    // Only send what came in this call. Only the send owns its invocation id.
    const direct = resourceId(await call(null, 'message_person', {who}), 'Direct');
    if (!direct) throw unavailable();
    const sent = await call(direct, 'send', {body, attachments}, options);
    const message = resourceId(sent, 'Message');
    if (!message) throw unavailable();
    return answer(sent, {accepted: true, message: encodeURIComponent(message)});
  }
  let channel = args?.where?.channel, id;
  if (item) {
    const path = resource.slice(ITEM.length).split('/');
    if (path.length !== 2 || !path.every(text)) throw missing();
    try { [channel, id] = path.map(decodeURIComponent); } catch { throw missing(); }
  }
  const size = Number.isSafeInteger(args?.pageSize) ? Math.max(1, Math.min(200, args.pageSize)) : 60;
  const reply = await readMessages(peer, call, person, channel, size, id);
  check();
  return reply;
}
