// A workspace's app as a web page, for a browser that is already a device of
// one of the workspace's members (it signed in to Tilo here before).
//
// The page holds no app: the server renders the app's view as HTML. This
// script proves the browser's device to the server on a WebTransport session,
// with the handshake every device's session opens with, asks for the page,
// and sends back each click and edit, one at a time, applying the elements
// that changed. Typing shows at once in the field itself; the server's answer
// never moves the caret: a field being typed in keeps its own text until the
// person stops, and is only then set to the server's, if that differs.

const CLIENT_TAG = new TextEncoder().encode('tilo-server-auth-v2/client\0');
const MAX_FRAME = 8 * 1024 * 1024;

// ---- BLAKE3 (the handshake's digests and an act's signed call) ----

const IV = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
const PERMUTE = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const CHUNK_START = 1, CHUNK_END = 2, PARENT = 4, ROOT = 8;

/** BLAKE3's compression of one 64-byte `block` (as 16 words): the first eight words of what it
 * outputs, the chaining value. */
function compress(cv, block, counter, length, flags) {
  let m = block;
  const v = [...cv, IV[0], IV[1], IV[2], IV[3], counter >>> 0, Math.floor(counter / 2 ** 32), length, flags];
  const rotr = (x, n) => ((x >>> n) | (x << (32 - n))) >>> 0;
  const g = (a, b, c, d, x, y) => {
    v[a] = (v[a] + v[b] + x) >>> 0; v[d] = rotr(v[d] ^ v[a], 16);
    v[c] = (v[c] + v[d]) >>> 0; v[b] = rotr(v[b] ^ v[c], 12);
    v[a] = (v[a] + v[b] + y) >>> 0; v[d] = rotr(v[d] ^ v[a], 8);
    v[c] = (v[c] + v[d]) >>> 0; v[b] = rotr(v[b] ^ v[c], 7);
  };
  for (let round = 0; round < 7; round++) {
    g(0, 4, 8, 12, m[0], m[1]); g(1, 5, 9, 13, m[2], m[3]);
    g(2, 6, 10, 14, m[4], m[5]); g(3, 7, 11, 15, m[6], m[7]);
    g(0, 5, 10, 15, m[8], m[9]); g(1, 6, 11, 12, m[10], m[11]);
    g(2, 7, 8, 13, m[12], m[13]); g(3, 4, 9, 14, m[14], m[15]);
    m = PERMUTE.map(i => m[i]);
  }
  return Array.from({length: 8}, (_, i) => (v[i] ^ v[i + 8]) >>> 0);
}

const words = (bytes, at, length) => {
  const block = new Uint8Array(64);
  block.set(bytes.subarray(at, at + length));
  const view = new DataView(block.buffer);
  return Array.from({length: 16}, (_, i) => view.getUint32(i * 4, true));
};

/** BLAKE3 of `input`. */
export function blake3(input) {
  // What a node of the tree outputs, compressed last: as a chaining value, or with ROOT, the hash.
  const output = (cv, block, counter, length, flags) => extra => compress(cv, block, counter, length, flags | extra);
  const chunk = index => {
    const start = index * 1024;
    const length = Math.min(1024, input.length - start);
    const blocks = Math.max(1, Math.ceil(length / 64));
    let cv = IV;
    for (let b = 0; b < blocks - 1; b++) cv = compress(cv, words(input, start + b * 64, 64), index, 64, b === 0 ? CHUNK_START : 0);
    const last = length - (blocks - 1) * 64;
    return output(cv, words(input, start + (blocks - 1) * 64, last), index, last, (blocks === 1 ? CHUNK_START : 0) | CHUNK_END);
  };
  // A subtree's left half holds the largest power of two of its chunks that leaves the right one.
  const tree = (first, count) => {
    if (count === 1) return chunk(first);
    const left = 2 ** Math.floor(Math.log2(count - 1));
    return output(IV, [...tree(first, left)(0), ...tree(first + left, count - left)(0)], 0, 64, PARENT);
  };
  const root = tree(0, Math.max(1, Math.ceil(input.length / 1024)))(ROOT);
  const out = new Uint8Array(32);
  const view = new DataView(out.buffer);
  root.forEach((word, i) => view.setUint32(i * 4, word, true));
  return out;
}

// ---- The certificate, read exactly ----

/** `text` as JSON, its integers past what a number holds exactly as BigInt:
 * a certificate's nanosecond times are signed, so a rounded one is another. */
export function parseExact(text) {
  let at = 0;
  const blank = () => { while (/\s/.test(text[at])) at++; };
  const value = () => {
    blank();
    const c = text[at];
    if (c === '{') {
      at++; const object = {}; blank();
      if (text[at] === '}') { at++; return object; }
      for (;;) {
        blank(); const key = value(); blank(); at++; // ':'
        object[key] = value(); blank();
        if (text[at++] === '}') return object;
      }
    }
    if (c === '[') {
      at++; const list = []; blank();
      if (text[at] === ']') { at++; return list; }
      for (;;) { list.push(value()); blank(); if (text[at++] === ']') return list; }
    }
    if (c === '"') {
      const start = at; at++;
      while (text[at] !== '"') at += text[at] === '\\' ? 2 : 1;
      at++;
      return JSON.parse(text.slice(start, at));
    }
    const literal = /^(-?\d+(\.\d+)?([eE][+-]?\d+)?|true|false|null)/.exec(text.slice(at))[0];
    at += literal.length;
    if (/^-?\d+$/.test(literal)) {
      const big = BigInt(literal);
      return big >= BigInt(Number.MIN_SAFE_INTEGER) && big <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(big) : big;
    }
    return JSON.parse(literal);
  };
  return value();
}

// ---- postcard, as the server reads the handshake ----

class Writer {
  constructor() { this.bytes = []; }
  byte(b) { this.bytes.push(b & 0xff); }
  raw(bytes) { for (const b of bytes) this.bytes.push(b); }
  varint(n) {
    let value = BigInt(n);
    do {
      let b = Number(value & 0x7fn);
      value >>= 7n;
      if (value) b |= 0x80;
      this.byte(b);
    } while (value);
  }
  str(s) { const bytes = new TextEncoder().encode(s); this.varint(bytes.length); this.raw(bytes); }
  done() { return Uint8Array.from(this.bytes); }
}

const EXTENDED = {foreign: 1, agent: 4, stand_in: 8, issued: 16, server_key: 32, browser_pages: 64, workspace_service: 128};

function uuidBytes(text) {
  const hex = text.replaceAll('-', '');
  return Array.from({length: 16}, (_, i) => parseInt(hex.slice(i * 2, i * 2 + 2), 16));
}

/** `cert` (as the certificate's JSON reads, [`parseExact`]) in postcard. */
export function writeCert(w, cert) {
  w.raw(cert.user_public_key);
  w.raw(cert.device_public_key);
  w.str(cert.device_label);
  const caps = cert.capabilities;
  const issued = Boolean(cert.issuer);
  let extended = 0;
  for (const [name, bit] of Object.entries(EXTENDED)) {
    if (name === 'issued' ? issued : name === 'agent' ? caps.agent != null : caps[name]) extended |= bit;
  }
  const flags = [caps.can_own_workspaces ? 1 : 0, caps.can_admit_devices ? 1 : 0, 0, 0];
  if (extended & ~EXTENDED.foreign) {
    w.byte(3); w.byte(extended);
    if (caps.agent != null) { if (caps.agent === 'all') w.byte(0); else { w.byte(1); w.raw(uuidBytes(caps.agent)); } }
  } else if (caps.foreign) {
    w.byte(2);
  }
  w.raw(flags);
  w.varint(cert.issued_at_ns);
  if (cert.expires_at_ns == null) w.byte(0); else { w.byte(1); w.varint(cert.expires_at_ns); }
  w.varint(cert.signature.length); w.raw(cert.signature);
  if (issued) writeCert(w, cert.issuer);
}

/** The hello a device opens its session with: its protocol version, its
 * certificate, its challenge and no entry. */
export function hello(protocol, cert, nonce) {
  const w = new Writer();
  w.varint(protocol);
  writeCert(w, cert);
  w.raw(nonce);
  w.byte(0);
  return w.done();
}

class Reader {
  constructor(bytes) { this.bytes = bytes; this.at = 0; }
  byte() { if (this.at >= this.bytes.length) throw new RangeError('short'); return this.bytes[this.at++]; }
  take(n) { if (this.at + n > this.bytes.length) throw new RangeError('short'); const out = this.bytes.slice(this.at, this.at + n); this.at += n; return out; }
  varint() { let shift = 0n, value = 0n, b; do { b = this.byte(); value |= BigInt(b & 0x7f) << shift; shift += 7n; } while (b & 0x80); return value; }
}

function skipCert(r) {
  r.take(64);
  r.take(Number(r.varint()));
  const first = r.byte();
  let issued = false;
  if (first === 3) {
    const extended = r.byte();
    issued = Boolean(extended & EXTENDED.issued);
    if (extended & EXTENDED.agent && r.byte() === 1) r.take(16);
    r.take(4);
  } else if (first === 2) {
    r.take(4);
  } else {
    r.take(3);
  }
  r.varint();
  if (r.byte()) r.varint();
  r.take(Number(r.varint()));
  if (issued) skipCert(r);
}

/** The server's challenge from its ack: what this device signs back. */
export function serverNonce(ack) {
  const r = new Reader(ack);
  r.varint();
  skipCert(r);
  return r.take(32);
}

/** The third message: this device's signature over the server's challenge. */
export async function ack2(sign, nonce) {
  const digest = blake3(Uint8Array.from([...CLIENT_TAG, ...nonce]));
  const signature = await sign(digest);
  const w = new Writer();
  w.varint(signature.length); w.raw(signature);
  return w.done();
}

// ---- An act, signed by the person's device ----
// What the device serving the page checks before the act runs, and every holder of the change it
// makes checks again (`signed_invocation.rs`): the statement's exact bytes, its BLAKE3, signed
// under the invocation domain.

const INVOCATION_DOMAIN = new TextEncoder().encode('tilo-invocation-v1\0');
const ARGUMENTS_DOMAIN = new TextEncoder().encode('tilo-invocation-arguments-v1\0');

/** `value` as JSON with every object's keys sorted: the form the arguments are hashed in. */
function canonical(value) {
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`;
  if (value && typeof value === 'object') {
    return `{${Object.keys(value).sort().map(key => `${JSON.stringify(key)}:${canonical(value[key])}`).join(',')}}`;
  }
  return JSON.stringify(value);
}

/** `data`'s bytes as lowercase hex, two digits each: how the wire spells a key, a hash or a signature. */
const hex = data => Array.from(data, b => b.toString(16).padStart(2, '0')).join('');

function u64(n) {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(n), true);
  return out;
}

/** The hash a signed call binds its argument by: the argument's form, then its text as is, or its
 * object as JSON with every object's keys sorted. `argument` is `{Json: object}`, `{Text: text}`
 * or none. */
function argumentHash(argument) {
  const encoder = new TextEncoder();
  const tagged = argument?.Json !== undefined ? [2, ...encoder.encode(canonical(argument.Json))]
    : argument?.Text !== undefined ? [1, ...encoder.encode(argument.Text)]
    : [0];
  return blake3(Uint8Array.from([...ARGUMENTS_DOMAIN, ...tagged]));
}

/** The call `device` signs in `workspace` on `target` (`{provider, resource, action}`) with
 * `argument` (`{Json: object}`, `{Text: text}` or none): the signed statement, as the wire carries
 * it, with the argument. Its issue time is a whole second, which a number holds exactly. */
export async function signedCall(device, workspace, {provider, resource, action}, argument,
  {invocation = crypto.randomUUID(), issuedAtNs = Math.floor(Date.now() / 1000) * 1e9} = {}) {
  const encoder = new TextEncoder();
  const bytes = [];
  const text = value => { const encoded = encoder.encode(value); bytes.push(...u64(encoded.length), ...encoded); };
  const arguments_ = argumentHash(argument);
  const signer = Uint8Array.from(device.cert.device_public_key);
  text(workspace);
  bytes.push(...uuidBytes(invocation));
  text(provider); text(resource); text(action);
  bytes.push(...arguments_, 0, ...u64(issuedAtNs), ...signer);
  const signature = await device.sign(Uint8Array.from([...INVOCATION_DOMAIN, ...blake3(Uint8Array.from(bytes))]));
  const cert = new Writer();
  writeCert(cert, device.cert);
  return {
    signed: {
      workspace, invocation, target: {provider, address: {resource, action}},
      arguments: hex(arguments_), on_behalf_of: null, issued_at_ns: issuedAtNs,
      signer: hex(signer), signature: hex(signature), signer_cert: hex(cert.done()),
    },
    argument: argument ?? 'None',
  };
}

/** The call `device` signs for `act` (`{id, target, action}`, and the `call` a press is for) on a
 * page of `app` (its id) in `workspace`: [`signedCall`] of the app's `act`, the act its argument. */
export function signedAct(device, workspace, app, act, options) {
  return signedCall(device, workspace, {provider: app, resource: app, action: 'act'}, {Json: act}, options);
}

// ---- A call on the person's own record of the shell ----
// A page a person opens on someone else's computer shows their own desktop, which the shell keeps
// in a record of their own workspace, on their own devices only. The computer showing the page
// asks this browser to sign each read or write of that record, carries the call to their devices
// and keeps nothing; their devices decide it by this signature alone. So the browser signs that one
// call and nothing else: in the workspace its own root key derives, on the shell's record for the
// page's workspace, as the devices that decide it derive both.

/** The shell's app id, which names the record's kind and the call's provider. */
const SHELL = 'so.tilo.shell';
/** What a call on the person's own shell record may do with it: read it. What they change on
 * their desktop here, their own devices carry out; the page authors none of it. */
const OWN_RECORD_ACTIONS = new Set(['own-record.read']);

/**
 * What a page that opened no call answers `step` (`{request_id, command}`) with by itself: every
 * step but a join, so its live peer opens only when the person joins. Null for a join.
 */
export function answeredInNoCall(step) {
  if (step?.command?.command?.op === 'join') return null;
  return {request_id: step?.request_id, answer: {refused: 'this page carries no call'}};
}

/**
 * Quiet `call`, the browser's call (`web/voice.mjs`), if there is one: its microphone off, its
 * camera and shared screen stopped. Each is asked on its own, so one that fails stops none of
 * the others. Settles once each has been carried out or has failed.
 */
export function quietCall(call) {
  if (!call) return Promise.resolve();
  return Promise.all([
    () => call.setMuted(true),
    () => call.setVideo('camera', false),
    () => call.setVideo('screen', false),
  ].map(quieted => Promise.resolve().then(quieted)
    .catch(error => console.warn('calls: the page could not quiet its call', error))));
}

/** The id of the person's own workspace, from their root key (32 bytes): the BLAKE3 of the root
 * under the workspace's domain, its first 16 bytes as a version 4 uuid. */
export function ownWorkspace(root) {
  const digest = blake3(Uint8Array.from([...new TextEncoder().encode('tilo admin workspace v1\0'), ...root]));
  const bytes = digest.slice(0, 16);
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const text = hex(bytes);
  return `${text.slice(0, 8)}-${text.slice(8, 12)}-${text.slice(12, 16)}-${text.slice(16, 20)}-${text.slice(20)}`;
}

/** The id of the shell's record of its person for the workspace `desktop` (its id): kept in their
 * own workspace, one for each workspace whose desktop they open. */
export function ownShellRecord(desktop) {
  return `derived:context.${desktop}@derived:tl.${SHELL}@tab:0000000000000000`;
}

/** The call `device` signs for `asked` (the page's host's `{workspace, record, action, argument}`)
 * on the page of the workspace `desktop`: [`signedCall`] of it, once it is a read or a write of the
 * shell's record of `device`'s person for `desktop`, in their own workspace. Anything else is
 * refused, signed by nobody. */
export async function signedOwnRecord(device, desktop, asked, options) {
  const workspace = ownWorkspace(Uint8Array.from(device.cert.user_public_key));
  if (asked.workspace !== workspace) throw new Error('this browser signs only calls in your own workspace');
  if (asked.record !== ownShellRecord(desktop)) throw new Error('this browser signs only calls on your own desktop');
  if (!OWN_RECORD_ACTIONS.has(asked.action)) throw new Error('this browser signs only reads of your own desktop');
  const argument = asked.argument === 'None' ? null : asked.argument;
  return signedCall(device, workspace, {provider: SHELL, resource: asked.record, action: asked.action}, argument, options);
}

// ---- Frames: a little-endian u32 length, then the bytes ----

function framed(bytes) {
  const out = new Uint8Array(4 + bytes.length);
  new DataView(out.buffer).setUint32(0, bytes.length, true);
  out.set(bytes, 4);
  return out;
}

function frames(readable) {
  const reader = readable.getReader();
  let buffered = new Uint8Array(0);
  return async function next() {
    for (;;) {
      if (buffered.length >= 4) {
        const length = new DataView(buffered.buffer, buffered.byteOffset).getUint32(0, true);
        if (length > MAX_FRAME) throw new Error('frame too large');
        if (buffered.length >= 4 + length) {
          const frame = buffered.slice(4, 4 + length);
          buffered = buffered.slice(4 + length);
          return frame;
        }
      }
      const {value, done} = await reader.read();
      if (done) return null;
      const joined = new Uint8Array(buffered.length + value.length);
      joined.set(buffered); joined.set(value, buffered.length);
      buffered = joined;
    }
  };
}

// ---- This browser's devices ----

/** The device keys this browser holds that it kept a certificate of: each
 * `{cert, sign}`, newest certificate first. */
async function devices() {
  const {certifiedDeviceKeys} = await siteModule('device-key.mjs');
  const found = (await certifiedDeviceKeys()).map(({certificate, privateKey}) => ({
    cert: parseExact(certificate).cert,
    certificate,
    publicKey: Uint8Array.from(parseExact(certificate).cert.device_public_key),
    sign: async digest => new Uint8Array(await crypto.subtle.sign({name: 'Ed25519'}, privateKey, digest)),
  }));
  return found.sort((a, b) => (BigInt(b.cert.issued_at_ns) > BigInt(a.cert.issued_at_ns) ? 1 : -1));
}

// ---- The session ----

/** Open a session at the server and prove `device` on it: `{send, next, close}`,
 * or `null` when the server refused the device. */
async function session(config, device) {
  const {origin, path, certificate_sha256: pinned} = config.link;
  const options = pinned ? {serverCertificateHashes: [{algorithm: 'sha-256', value: Uint8Array.from(pinned)}]} : {};
  const transport = new WebTransport(origin + path, options);
  await transport.ready;
  const stream = await transport.createBidirectionalStream();
  const writer = stream.writable.getWriter();
  const next = frames(stream.readable);
  const nonce = crypto.getRandomValues(new Uint8Array(32));
  await writer.write(framed(hello(config.protocol, device.cert, nonce)));
  const ack = await next();
  // An empty frame stands before a refusal; a short one is the server's
  // version alone. Either way this device is not let in.
  if (!ack || ack.length < 64) { transport.close(); return null; }
  await writer.write(framed(await ack2(device.sign, serverNonce(ack))));
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  return {
    send: ask => writer.write(framed(encoder.encode(JSON.stringify(ask)))),
    next: async () => { const frame = await next(); return frame && JSON.parse(decoder.decode(frame)); },
    close: () => transport.close(),
    closed: transport.closed,
  };
}

// ---- This browser's person ----
// The site's own modules are served above the page's address (`<entry>w/<workspace>`), under the
// version directory `version.json` names: the person's root lives there (`identity.mjs`), which
// is what approves a browser waiting to be signed in, and the browser's device keys do too
// (`device-key.mjs`). A page pressed before it is in waits on it.
const modules = new Map();
let moduleBase = null;
function resolveModuleBase() {
  if (!moduleBase) {
    moduleBase = (async () => {
      const at = location.pathname.indexOf('/w/');
      const base = new URL(at < 0 ? '/' : location.pathname.slice(0, at + 1), location.href);
      const response = await fetch(new URL('version.json', base), {cache: 'no-store'});
      if (response.ok) {
        const {version} = await response.json();
        if (typeof version === 'string' && version) return new URL(`v/${version}/`, base);
      } else if (response.status !== 404) {
        throw new Error(`the site answered ${response.status}`);
      }
      // Unversioned bundle (local `cargo web` or integration `site.mjs`):
      // modules sit directly at the site's base.
      return base;
    })().catch(error => {
      moduleBase = null;
      throw error;
    });
  }
  return moduleBase;
}
function siteModule(name) {
  if (!modules.has(name)) {
    modules.set(name, (async () => {
      const base = await resolveModuleBase();
      return import(new URL(name, base).href);
    })().catch(error => {
      modules.delete(name);
      throw error;
    }));
  }
  return modules.get(name);
}

// ---- The person's notifications, while the page is not in front ----
// A notice an app sends on one of the person's devices is kept in the record of their devices while
// it is shown, and every device of theirs shows it from there (the server sends them over this
// page's stream). A page nobody looks at shows nothing of its view, so it raises them as browser
// notifications instead; one in front has the page itself. What the person does with one here —
// clicking it, or dismissing it — is an answer in the record, so it leaves every device of theirs.

/** The browser notifications a page raises for the notices the person's devices show, while it is
 * not in front. `follow(list)` is what the record holds now: a notice in it is raised, one that
 * left it is taken away, and while the page is in front none is shown at all.
 * `visibilityChanged()` is the page coming in front or going away. `Notification` is the browser's
 * own, `hidden()` whether the page is not in front, `answer(id)` says the person is done with a
 * notice in the record, and `focus()` brings the page in front. */
export function browserNotices({hidden, Notification: Kind, answer, focus}) {
  // The notification each notice is raised as, by the record's id.
  const raised = new Map();
  // What the person here is done with: the record may show it for another moment, and a notice
  // they just dismissed is not raised again.
  const answered = new Set();
  let notices = [];
  // Take one away here without answering it: its person did not touch it.
  const take = id => {
    const notification = raised.get(id);
    if (!notification) return;
    raised.delete(id);
    // Ours, so the browser's closing of it is not the person's.
    notification.onclose = null;
    notification.close?.();
  };
  const raise = notice => {
    const notification = new Kind(notice.title || notice.app_name, {
      body: notice.body,
      tag: notice.id,
      requireInteraction: notice.urgency >= 2,
    });
    raised.set(notice.id, notification);
    const personDone = () => {
      answered.add(notice.id);
      answer(notice.id);
    };
    notification.onclick = () => {
      focus();
      take(notice.id);
      personDone();
    };
    // The person dismissed it from the browser's own list: an answer like any other.
    notification.onclose = () => {
      raised.delete(notice.id);
      personDone();
    };
  };
  const follow = list => {
    notices = list;
    if (!hidden()) {
      for (const id of [...raised.keys()]) take(id);
      return;
    }
    const there = new Set(list.map(notice => notice.id));
    for (const id of [...answered]) if (!there.has(id)) answered.delete(id);
    for (const id of [...raised.keys()]) if (!there.has(id)) take(id);
    for (const notice of list) {
      if (raised.has(notice.id) || answered.has(notice.id) || Kind.permission !== 'granted') continue;
      // A browser that refuses them anyway says nothing useful to the person here, and the page
      // goes on without: it is not worth the page.
      try {
        raise(notice);
      } catch (error) {
        console.warn('notices: the browser showed none', error);
      }
    }
  };
  const visibilityChanged = () => {
    if (!hidden()) {
      for (const id of [...raised.keys()]) take(id);
      return;
    }
    follow(notices);
  };
  return {follow, visibilityChanged};
}

// ---- The page ----

const PEER_PREFERENCE_KEY = 'tilo-web-peer';
const BROWSER_PEER_WORKSPACES_KEY = 'tilo-browser-peer-workspaces';

/** Remember `workspace` as needing browser-as-peer in this tab/session so the
 * entry opens it directly in the browser without adding query parameters to
 * the URL. */
function rememberBrowserPeerWorkspace(workspace, storage = globalThis.sessionStorage) {
  if (!workspace || !storage) return;
  try {
    const raw = JSON.parse(storage.getItem(BROWSER_PEER_WORKSPACES_KEY) ?? '[]');
    const list = Array.isArray(raw) ? raw.filter(item => typeof item === 'string' && item) : [];
    if (!list.includes(workspace)) list.push(workspace);
    storage.setItem(BROWSER_PEER_WORKSPACES_KEY, JSON.stringify(list));
  } catch { /* No storage: fall back silently. */ }
}

/** Whether this browser already holds a remembered host membership (signed in). */
function hasStoredMembership(storage = globalThis.localStorage) {
  try {
    const raw = JSON.parse(storage?.getItem('tilo-host-memberships') ?? 'null');
    return Boolean(raw && typeof raw === 'object' && Object.keys(raw).length > 0);
  } catch {
    return false;
  }
}

/** The canonical browser-as-peer URL (`/#/w/<workspace>[/<app>/-/<show>]`)
 * for `address` under `base`: never puts execution-mode query parameters into
 * the address bar. */
export function browserPeerUrl(address, {base = '/'} = {}) {
  const root = typeof base === 'string' && base ? (base.endsWith('/') ? base : `${base}/`) : '/';
  if (!address?.workspace) return root;
  let hash = `#/w/${encodeURIComponent(address.workspace)}`;
  if (address.app && address.app !== 'desktop') {
    const appId = address.app.includes('.') ? address.app : `so.tilo.${address.app}`;
    hash += `/${encodeURIComponent(appId)}`;
    if (address.show) hash += `/-/${encodeURIComponent(address.show)}`;
  }
  return `${root}${hash}`;
}

/** Classify a page refusal or connection failure into concise user-facing copy,
 * at most two clear recovery actions, and copyable technical details. */
export function describePageProblem(kind, {refusal = null, address = null, link = null, error = null, triedDevices = 0, base = '/'} = {}) {
  const isNamedApp = Boolean(address?.app && address.app !== 'desktop');
  const appTitle = isNamedApp ? address.app[0].toUpperCase() + address.app.slice(1) : 'This workspace';
  const targetName = isNamedApp ? appTitle : 'this workspace';
  const workspaceUrl = address?.workspace ? `/w/${encodeURIComponent(address.workspace)}` : base;
  const workspacesAction = {label: 'Workspaces', href: base};
  const backAction = isNamedApp ? {label: 'Back to workspace', href: workspaceUrl} : workspacesAction;
  const localAction = address?.workspace
    ? {label: 'Open on this device', href: browserPeerUrl(address, {base}), action: 'browser_peer'}
    : null;
  const retryAction = {label: 'Try again', action: 'retry'};

  const reasonKey = kind === 'server_refusal'
    ? (typeof refusal === 'string'
      ? refusal
      : refusal && typeof refusal === 'object'
        ? Object.keys(refusal)[0] ?? 'unknown'
        : 'unknown')
    : kind;
  const serverDetail = refusal && typeof refusal === 'object' && typeof refusal.unavailable === 'string'
    ? refusal.unavailable
    : refusal && typeof refusal === 'object' && refusal.reopened?.request
      ? `reopened during ${refusal.reopened.request}`
      : null;

  const lines = [];
  lines.push(`reason: ${reasonKey}`);
  if (serverDetail) lines.push(`server: ${serverDetail}`);
  if (error) lines.push(`error: ${error?.message ?? String(error)}`);
  if (address?.workspace) lines.push(`workspace: ${address.workspace}`);
  if (address?.app) lines.push(`app: ${address.app}`);
  if (address?.show) lines.push(`show: ${address.show}`);
  if (link?.origin) lines.push(`origin: ${link.origin}`);
  if (triedDevices > 0) lines.push(`devices tried: ${triedDevices}`);
  const details = lines.join('\n');

  switch (reasonKey) {
    case 'not_member':
      return {
        heading: 'No access to this workspace',
        body: 'This account isn’t a member of this workspace. Switch to one of your workspaces, or ask a member for an invite.',
        actions: [{...workspacesAction, primary: true}],
        details,
      };
    case 'stored_copy':
      return {
        heading: 'Encrypted workspace',
        body: 'This server holds an encrypted copy and doesn’t have the keys to open it. Open it on this device instead.',
        actions: localAction ? [{...localAction, primary: true}, workspacesAction] : [{...workspacesAction, primary: true}],
        details,
      };
    case 'elsewhere':
      return {
        heading: 'Workspace not found here',
        body: 'This workspace isn’t hosted on this server. It may have moved or been removed.',
        actions: [{...workspacesAction, primary: true}],
        details,
      };
    case 'no_such_app':
      return {
        heading: `${appTitle} isn’t on this server`,
        body: 'This server can’t run this page directly. Open it on this device instead.',
        actions: localAction ? [{...localAction, primary: true}, backAction] : [{...backAction, primary: true}],
        details,
      };
    case 'unavailable':
      return {
        heading: `Couldn’t open ${targetName}`,
        body: 'The server couldn’t load this page right now.',
        actions: localAction ? [{...retryAction, primary: true}, localAction] : [{...retryAction, primary: true}, backAction],
        details,
      };
    case 'reopened_loop':
      return {
        heading: `${appTitle} didn’t finish loading`,
        body: 'The page restarted before it could open. Try again or open it on this device.',
        actions: localAction ? [{...retryAction, primary: true}, localAction] : [{...retryAction, primary: true}, backAction],
        details,
      };
    case 'no_webtransport':
      return {
        heading: 'Live server pages aren’t supported in this browser',
        body: 'Open this workspace on this device instead, or use a browser with WebTransport.',
        actions: localAction ? [{...localAction, primary: true}, workspacesAction] : [{...workspacesAction, primary: true}],
        details,
      };
    case 'no_link':
      return {
        heading: 'Live server pages aren’t enabled here',
        body: 'This server isn’t configured for live pages yet. Open this workspace on this device instead.',
        actions: localAction ? [{...localAction, primary: true}, workspacesAction] : [{...workspacesAction, primary: true}],
        details,
      };
    case 'not_signed_in':
      return {
        heading: 'Sign in to continue',
        body: 'Sign in to Tilo to open this workspace.',
        actions: [{label: 'Sign in', href: base, primary: true}],
        details,
      };
    case 'device_store_failed':
      return {
        heading: 'Couldn’t read this device’s sign-in key',
        body: 'This browser couldn’t access its saved sign-in key.',
        actions: localAction ? [{...retryAction, primary: true}, localAction] : [{...retryAction, primary: true}],
        details,
      };
    case 'connection_failed':
      return {
        heading: 'Couldn’t reach this server',
        body: 'The connection timed out or dropped before the page could open.',
        actions: localAction ? [{...retryAction, primary: true}, localAction] : [{...retryAction, primary: true}],
        details,
      };
    default:
      return {
        heading: `Couldn’t open ${targetName}`,
        body: 'This page isn’t available right now.',
        actions: localAction ? [{...retryAction, primary: true}, localAction] : [{...retryAction, primary: true}, backAction],
        details,
      };
  }
}

// The resource id stays whole. It can contain slashes or colons, and the
// app's page finds the corresponding local row by its published address.
// Only the host supplies the workspace. Unknown addresses retain activation.
export function resourceLinks(root, workspace) {
  for (const link of root.querySelectorAll('a[data-resource]')) {
    const id = link.dataset.resource;
    const app = /^tl:so\.tilo\.([a-z0-9-]+):.+$/u.exec(id)?.[1];
    if (!app || !/^[a-zA-Z0-9-]+$/.test(workspace)) continue;
    link.setAttribute('href', '/w/' + workspace + '/' + app + '/' + encodeURIComponent(id));
  }
}

// A visible link chosen by the reader takes precedence over the
// transcript's automatic reading position for this layout.
const referenceWidth = new WeakMap();
const conversationPane = list => list.closest('[data-w="Docked"] > :first-child') ?? list;

// A result is a second hosted view, with its own stream and the same access
// checks as opening the link in a tab. Keep it outside the tree patched by
// Assistant. Back across this boundary must never reopen the conversation.
export function conversationResults(page, address) {
  if (!['assistant', 'so.tilo.assistant'].includes(address.app) || self !== top) return null;
  const narrow = matchMedia('(max-width: 899px)');
  let panel, opener, leaving, parentPath, expanded, conversation;
  // Loading the frame only fetches the host. Its first view can arrive
  // several round trips later, after the workspace has opened its keys.
  const waiting = new MutationObserver(([entry]) => present(entry.target));
  const present = root => {
    if (root?.matches('[data-state="opening"],[data-state="loading"]')) {
      panel.querySelector('.result-wait').textContent = root.querySelector('.tilo-state-wait')?.textContent ?? '';
      waiting.observe(root, {attributes:true, attributeFilter:['data-state']});
      return;
    }
    // A refusal has its own actions. Reveal it just like a ready editor.
    waiting.disconnect();
    panel.querySelector('.result-wait').textContent = '';
    panel.removeAttribute('aria-busy');
  };
  // Browser scroll anchoring usually tracks the first visible paragraph.
  // Rewrapping that paragraph can carry the reference out of sight. Keep
  // its line steady only while visible and reading back through history.
  const reflow = change => {
    const list = opener?.isConnected && opener.closest('[data-follow-end]');
    if (!list || narrow.matches) return change();
    const pane = conversationPane(list);
    if (pane.scrollHeight - pane.clientHeight - pane.scrollTop <= 2) return change();
    const bounds = pane.getBoundingClientRect();
    const before = opener.getBoundingClientRect();
    if (before.bottom <= bounds.top || before.top >= bounds.bottom) return change();
    change();
    const delta = opener.getBoundingClientRect().top - before.top;
    if (Math.abs(delta) > 0.5) pane.scrollTop += delta;
    referenceWidth.set(pane, pane.clientWidth);
  };
  const divider = document.createElement('div');
  divider.className = 'tilo-result-divider';
  divider.setAttribute('role', 'separator');
  divider.setAttribute('aria-label', 'Resize conversation');
  divider.setAttribute('aria-orientation', 'vertical');
  divider.setAttribute('aria-controls', page.id);
  const split = paneDivider(divider, {
    minimum: 400,
    initial: width => Math.min(.44, 720 / width) * 100,
    apply(width) {
      const value = width + 'px';
      if (page.style.getPropertyValue('--conversation-width') === value) return;
      const setWidth = () => {
        page.style.setProperty('--conversation-width', value);
        panel.style.setProperty('--conversation-width', value);
      };
      // On open the width only takes effect when data-beside is set.
      if (page.hasAttribute('data-beside')) reflow(setWidth);
      else setWidth();
    },
  });
  const resource = href => {
    if (!URL.canParse(href, location.href)) return false;
    const url = new URL(href, location.href);
    const [, route, workspace, app, item] = url.pathname.split('/');
    return url.origin === location.origin && !url.username && !url.password &&
      route === 'w' && workspace === address.workspace && item && /^[a-z0-9-]+$/i.test(app) &&
      !['assistant', 'so.tilo.assistant', 'desktop'].includes(app) && !url.search;
  };
  const fit = () => {
    const compact = narrow.matches;
    const full = !compact && expanded;
    const chat = compact && conversation;
    split.layout(panel && !compact && !full ? document.documentElement.clientWidth : 0);
    page.inert = !!panel && (full || (compact && !chat));
    if (!panel) return;
    panel.toggleAttribute('data-expanded', full);
    panel.toggleAttribute('data-chat', chat);
    panel.querySelector('iframe').inert = chat;
    const assistant = panel.querySelector('.show-chat');
    assistant.setAttribute('aria-pressed', String(chat));
    if (chat && marked) assistant.title = 'Show reference in conversation';
    else assistant.removeAttribute('title');
    panel.querySelector('.show-work').setAttribute('aria-pressed', String(!chat));
    const expand = panel.querySelector('.expand-work');
    expand.title = full ? 'Show conversation' : 'Expand preview';
    expand.setAttribute('aria-label', expand.title);
    if (page.inert && !panel.contains(document.activeElement)) {
      panel.querySelector(compact ? '.show-work' : '.expand-work').focus({preventScroll:true});
    }
  };
  // Only mark the reference that opened this preview. A streaming reply
  // can re-render the link while the document stays open.
  let marked, reference;
  const occurrences = href => [...page.querySelectorAll('a[href]')].filter(link => link.href === href);
  const matchReference = () => {
    const href = panel?.querySelector('a').href;
    if (href && reference?.href === href && (!opener?.isConnected || opener.href !== href)) {
      // A reply can cite the same resource more than once. Reattach to
      // the chosen occurrence, even when all links were replaced together.
      opener = occurrences(href)[reference.index];
    }
    const link = href && opener?.isConnected && opener.href === href ? opener : null;
    if (panel) {
      const jump = panel.querySelector('.show-reference');
      jump.disabled = !link;
      if (!link) {
        jump.removeAttribute('aria-label');
        panel.querySelector('.show-chat').removeAttribute('title');
      } else jump.setAttribute('aria-label', 'Show in conversation: ' + jump.textContent);
      jump.title = jump.getAttribute('aria-label') || jump.textContent;
    }
    if (marked === link && marked?.hasAttribute('data-preview')) return;
    marked?.removeAttribute('data-preview');
    marked = link;
    marked?.setAttribute('data-preview', '');
  };
  const showReference = () => {
    if (!marked?.isConnected) return;
    expanded = false;
    conversation = true;
    fit();
    marked.focus({preventScroll:true});
    const bounds = conversationPane(marked.closest('[data-follow-end]') ?? page).getBoundingClientRect();
    const box = marked.getBoundingClientRect();
    if (box.top < bounds.top || box.bottom > bounds.bottom) {
      marked.scrollIntoView({block:'center', inline:'nearest',
        behavior:matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth'});
    }
  };
  const hide = (animate = true) => {
    leaving?.remove();
    leaving = null;
    if (!panel) return;
    const restore = panel.contains(document.activeElement);
    const old = panel;
    waiting.disconnect();
    split.stopDrag();
    panel = null;
    matchReference();
    old.inert = true;
    const motion = animate ? old.getAnimations() : [];
    if (motion.length) {
      leaving = old;
      Promise.allSettled(motion.map(m => m.finished)).then(() => {
        old.remove();
        if (leaving === old) leaving = null;
      });
    } else old.remove();
    window.removeEventListener('resize', fit);
    reflow(() => {
      delete page.dataset.beside;
      page.style.removeProperty('--conversation-width');
    });
    fit();
    if (restore && opener?.isConnected) opener.focus({preventScroll:true});
  };
  const escape = event => {
    if (!panel || event.defaultPrevented || event.isComposing || event.key !== 'Escape' ||
        event.target.closest?.('input,textarea,[contenteditable],[role=dialog],[role=menu]')) return;
    event.preventDefault();
    if (expanded && !narrow.matches) {
      expanded = false;
      fit();
    } else history.back();
  };
  const describe = (frame, href, label) => {
    panel.setAttribute('aria-label', label);
    panel.querySelector('strong').textContent = label;
    panel.querySelector('a').href = href;
    matchReference();
    const work = panel.querySelector('.show-work');
    work.querySelector('span').textContent = work.title = label;
    frame.title = label;
  };
  // Keep the divider, header and conversation mounted while switching
  // resources. A new frame gives each result its own navigation history.
  const load = ({href, label}) => {
    const frame = document.createElement('iframe');
    describe(frame, href, label);
    frame.src = href;
    waiting.disconnect();
    panel.querySelector('.result-wait').textContent = '';
    panel.setAttribute('aria-busy', 'true');
    frame.addEventListener('load', () => {
      if (!frame.isConnected || frame.parentElement !== panel) return;
      waiting.disconnect();
      present(frame.contentDocument?.getElementById('tilo-page'));
      frame.contentDocument?.addEventListener('keydown', escape);
    });
    frame.addEventListener('tilo-view-change', event => {
      if (!frame.isConnected || frame.parentElement !== panel || !history.state?.result) return;
      // Read the actual address from this same-origin document. Never
      // follow a supplied destination or cross a workspace boundary.
      const url = frame.contentDocument?.location.href;
      if (!url || !resource(url)) return;
      const title = event.detail || frame.title;
      if (panel.querySelector('a').href === url && title === frame.title) return;
      describe(frame, url, title);
      history.replaceState({result:{href:url, label:title}}, '');
    });
    const previous = panel.querySelector('iframe');
    if (previous) previous.replaceWith(frame);
    else panel.append(frame);
  };
  const show = result => {
    if (panel) {
      conversation = false;
      load(result);
      fit();
      (narrow.matches ? panel.querySelector('.show-work') : panel).focus({preventScroll:true});
      return;
    }
    hide(false);
    parentPath = location.pathname;
    panel = document.createElement('aside');
    panel.className = 'tilo-result';
    panel.tabIndex = -1;
    expanded = conversation = false;
    panel.innerHTML = '<header><button type="button" class="show-reference" title="Show in conversation">' +
      '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 14a4 4 0 0 1-4 4H9l-5 3V8a4 4 0 0 1 4-4h8a4 4 0 0 1 4 4zM8 9h8m-8 4h5"/></svg>' +
      '<strong></strong></button>' +
      '<div class="result-switch" role="group" aria-label="Show">' +
      '<button type="button" class="show-chat">Assistant</button>' +
      '<button type="button" class="show-work"><span></span></button></div>' +
      '<button type="button" class="expand-work"><svg viewBox="0 0 24 24" aria-hidden="true">' +
      '<path d="M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5"/><path d="M4 9h5V4m6 0v5h5M9 20v-5H4m11 5v-5h5"/></svg></button>' +
      '<a target="_blank" rel="noopener" aria-label="Open in new tab" title="Open in new tab">' +
      '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M14 4h6v6m0-6L10 14m0-9H6a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-4"/></svg></a>' +
      '<button type="button" aria-label="Close preview" title="Close preview (Esc)">' +
      '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg></button></header>';
    const work = panel.querySelector('.show-work');
    panel.querySelector('.show-reference').onclick = showReference;
    work.onclick = () => { expanded = conversation = false; fit(); };
    panel.querySelector('.show-chat').onclick = () => {
      if (conversation && marked) return showReference();
      expanded = false;
      conversation = true;
      fit();
    };
    panel.querySelector('.expand-work').onclick = () => { conversation = false; expanded = !expanded; fit(); };
    const close = panel.querySelector('header > button:last-child');
    close.addEventListener('click', () => history.back());
    const status = document.createElement('div');
    status.className = 'result-wait';
    status.setAttribute('role', 'status');
    panel.append(status, divider);
    load(result);
    page.after(panel);
    window.addEventListener('resize', fit);
    fit();
    reflow(() => { page.dataset.beside = ''; });
    // Announce the document before its actions. A repeated Enter while
    // opening a reference must not immediately close it again.
    if (!narrow.matches) panel.focus({preventScroll:true});
  };
  window.addEventListener('keydown', escape);
  page.addEventListener('click', event => {
    // A button in an app-provided row keeps its own action.
    const link = event.target.closest('a[href],button,input,textarea,select,[data-a]');
    if (!(link instanceof HTMLAnchorElement) || !link.hasAttribute('href') || event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey ||
        event.shiftKey || event.altKey || link.dataset.t || link.hasAttribute('download') ||
        (link.target && link.target !== '_self') || !resource(link.href)) return;
    event.preventDefault();
    const result = {href:link.href, label:link.getAttribute('aria-label') || link.innerText.trim() || 'Preview'};
    opener = link;
    reference = {href:result.href, index:occurrences(result.href).indexOf(link)};
    // Following another reference to this same document should not
    // discard a selection or an edit still on its way to the device.
    if (panel && panel.querySelector('a').href === result.href) {
      matchReference();
      conversation = false;
      fit();
      panel.querySelector('iframe').focus({preventScroll:true});
      return;
    }
    if (panel || history.state?.result) history.replaceState({result}, '');
    else history.pushState({result}, '');
    show(result);
  });
  return {
    refresh() {
      if (panel && marked && (!marked.isConnected || marked.href !== reference.href ||
          !marked.hasAttribute('data-preview'))) matchReference();
    },
    restore() {
      const result = history.state?.result;
      const same = location.pathname === parentPath;
      if (result && resource(result.href)) show(result);
      else if (panel) hide();
      else return false;
      return same;
    },
    hide,
  };
}

const sameAttributes = (to, from) => {
  for (const {name} of [...to.attributes]) if (!from.hasAttribute(name) && name !== 'contenteditable') to.removeAttribute(name);
  for (const {name, value} of from.attributes) if (to.getAttribute(name) !== value) to.setAttribute(name, value);
};

export function replacePageElement(old, fresh) {
  // Keep the focus stop and its moving thumb through a switch update.
  // The node number and action target identify the same control.
  if (old.matches('label[role=switch],button[role=switch]') && fresh.getAttribute('role') === 'switch' &&
      old.tagName === fresh.tagName && old.dataset.p && old.dataset.p === fresh.dataset.p &&
      old.dataset.t === fresh.dataset.t && old.dataset.a === fresh.dataset.a) {
    sameAttributes(old, fresh);
    old.replaceChildren(...fresh.childNodes);
    return;
  }
  // Markdown can turn plain text into several styled runs mid-stream.
  // Map the ends independently so a selection can cross a patch boundary.
  // Never carry a highlight onto different words or into another resource.
  const selection = selectedReply(old);
  if (!selection || !old.closest('[data-follow-end]')) {
    old.replaceWith(fresh);
    return;
  }
  const doc = old.ownerDocument;
  const point = (node, offset) => {
    if (!old.contains(node)) return [node, offset];
    const range = doc.createRange();
    range.selectNodeContents(old);
    range.setEnd(node, offset);
    const prefix = range.toString();
    if (!fresh.textContent.startsWith(prefix)) return null;
    let remaining = prefix.length;
    const walker = doc.createTreeWalker(fresh, NodeFilter.SHOW_TEXT);
    for (let text; (text = walker.nextNode());) {
      if (remaining <= text.length) return [text, remaining];
      remaining -= text.length;
    }
    return null;
  };
  const anchor = point(selection.anchorNode, selection.anchorOffset);
  const focus = point(selection.focusNode, selection.focusOffset);
  old.replaceWith(fresh);
  if (anchor && focus) selection.setBaseAndExtent(...anchor, ...focus);
  else selection.removeAllRanges();
}

// A hosted page may replace an entire conversation in one answer. Keep
// reading positions outside those nodes, local to this tab and address.
export function followConversations(page) {
  const positions = new Map();
  const live = new Map();
  const motion = matchMedia('(prefers-reduced-motion: no-preference)');
  const updateJump = (pane, state) => {
    const jump = pane.parentElement?.lastElementChild;
    if (!jump?.matches('.tilo-jump-latest')) return;
    const {position} = state;
    if (jump.inert !== position.pinned) jump.inert = position.pinned;
    if (!position.pinned) {
      const edge = (pane.offsetTop + pane.clientHeight) + 'px';
      if (jump.style.top !== edge) jump.style.top = edge;
    }
  };
  page.addEventListener('mousedown', event => {
    // Keep a draft's selection and the onscreen keyboard in place.
    if (event.target.closest('.tilo-jump-latest')) event.preventDefault();
  });
  page.addEventListener('click', event => {
    const jump = event.target.closest('.tilo-jump-latest');
    if (!jump) return;
    const pane = jump.parentElement.firstElementChild;
    const state = live.get(pane);
    if (!state) return;
    if (document.activeElement === jump) {
      if (!pane.hasAttribute('tabindex')) pane.tabIndex = -1;
      pane.focus({preventScroll:true});
    }
    selectedReply(pane)?.removeAllRanges();
    state.position.pinTop = pane.scrollTop;
    state.position.pinned = true;
    state.move.follow(state.position, pane.scrollHeight - pane.clientHeight, true, true);
    updateJump(pane, state);
  });
  const remember = pane => {
    const state = live.get(pane);
    if (!state || state.awaitingLayout || !pane.clientHeight) return;
    const {position} = state;
    // Our scroll event can arrive after the next patch has grown the list.
    if (position.pinned && Math.abs(position.pinTop - pane.scrollTop) <= 1) return;
    state.move.stop();
    position.pinTop = pane.scrollTop;
    const pinned = pane.scrollHeight - pane.clientHeight - position.pinTop <= 2;
    if (!pinned && state.width === pane.clientWidth) state.move.rememberLine();
    if (pinned === position.pinned) return;
    position.pinned = pinned;
    updateJump(pane, state);
  };
  const pin = pane => {
    const state = live.get(pane);
    if (!state || !pane.clientHeight) return;
    const {position} = state;
    const width = pane.clientWidth, height = pane.clientHeight;
    const same = state.width === width && state.height === height;
    if (!position.pinned && !state.awaitingLayout && width && state.width !== width) {
      if (referenceWidth.get(pane) === width) state.move.rememberLine(true);
      else state.move.restoreLine();
    }
    referenceWidth.delete(pane);
    state.width = width;
    state.height = height;
    updateJump(pane, state);
    // Back can rebuild a conversation behind the mobile list. The browser
    // ignores scrollTop until the pane participates in layout again.
    if (state.awaitingLayout) {
      state.awaitingLayout = false;
      pane.scrollTop = position.pinned ? pane.scrollHeight : position.pinTop;
      position.pinTop = pane.scrollTop;
      return;
    }
    const end = pane.scrollHeight - height;
    // A wheel or touch scroll can precede its event by a frame. Let it
    // interrupt even if a patch or a resize arrived in that same frame.
    if (!position.pinned || (pane.scrollTop < position.pinTop - 1 && end > pane.scrollTop + 2)) {
      remember(pane);
      return;
    }
    state.move.follow(position, end, same);
  };
  const resize = new ResizeObserver(entries => {
    for (const {target} of entries) pin(conversationPane(target));
  });
  page.addEventListener('scroll', event => remember(event.target), true);
  return address => {
    const lists = page.querySelectorAll('[data-follow-end]');
    if (!lists.length && !live.size) return;
    const current = new Set();
    for (const [index, list] of lists.entries()) {
      const pane = conversationPane(list);
      if (current.has(pane)) continue;
      current.add(pane);
      const key = JSON.stringify([address, index]);
      const previous = live.get(pane);
      if (previous?.list === list && previous.key === key) {
        // A patch can grow the content of a fixed-height scroll region
        // without changing its own size.
        if (pane === list) pin(pane);
        else updateJump(pane, previous);
        continue;
      }
      if (previous) resize.unobserve(previous.list);
      if (previous?.key === key) {
        previous.list = list;
        resize.observe(list);
        pin(pane);
        continue;
      }
      previous?.move.stop();
      const position = positions.get(key) ?? {pinned: true, pinTop: 0};
      const move = replyMotion(pane, motion, () => {
        remember(pane);
        // Selecting a line can stop motion without a scroll event.
        updateJump(pane, live.get(pane));
      });
      live.set(pane, {key, list, position, move, awaitingLayout: true});
      positions.delete(key);
      positions.set(key, position);
      if (positions.size > 64) positions.delete(positions.keys().next().value);
      pin(pane);
      resize.observe(pane);
      resize.observe(list);
    }
    for (const [pane, state] of live) {
      if (current.has(pane)) continue;
      state.move.stop();
      resize.unobserve(state.list);
      resize.unobserve(pane);
      live.delete(pane);
    }
  };
}

// This textarea belongs to the tab until the first conversation arrives.
// Keep it outside the patched page so loading keys or finishing an IME
// candidate never destroys the selection or sends an intermediate value.
export function openingDraft(page, address, typed) {
  const assistant = app => app === 'assistant' || app === 'so.tilo.assistant';
  if (!assistant(address.app) || self !== top) return null;
  const route = location.pathname;
  const panel = document.createElement('section');
  panel.className = 'tilo-opening';
  panel.innerHTML = `<div>
    <h1>What can I help with?</h1>
    <div class="tilo-opening-box">
      <textarea rows="2" aria-label="Ask your assistant" placeholder="Ask your assistant" autocomplete="off"></textarea>
      <div class="tilo-opening-bar">
        <span role="status"></span>
        <button type="button" hidden>Copy draft</button>
        <button type="button" hidden>Discard</button>
      </div>
    </div>
  </div>`;
  const input = panel.querySelector('textarea');
  const status = panel.querySelector('[role=status]');
  const [copy, dismiss] = panel.querySelectorAll('button');
  let composing = false, ready = false, closed = false;
  const close = () => {
    closed = true;
    panel.remove();
    input.value = '';
  };
  const keep = () => {
    ready = false;
    if (!input.value && !composing) return close();
    panel.classList.add('local');
    status.textContent = 'Unsent draft';
    copy.hidden = dismiss.hidden = false;
  };
  copy.onclick = async () => {
    try {
      await navigator.clipboard.writeText(input.value);
      status.textContent = 'Copied';
    } catch {
      input.focus();
      input.select();
      status.textContent = 'Select Copy to keep your draft';
    }
  };
  dismiss.onclick = close;
  input.addEventListener('input', () => {
    if (!copy.hidden) status.textContent = 'Unsent draft';
  });
  const handoff = () => {
    if (closed || !ready || composing) return;
    const active = document.activeElement === input;
    if (!active && !input.value) return close();
    // A transcript may contain other editable messages. Only the composer
    // in the fixed foot of a single, visible conversation is a destination.
    const fields = [...page.querySelectorAll(
      '[data-w="Docked"] > :not(:first-child) textarea[data-w="RichInput"][data-a=value][data-p]'
    )].filter(field => !field.disabled && !field.readOnly && !field.closest('[inert],[aria-hidden=true]')
      && field.getClientRects().length && getComputedStyle(field).visibility === 'visible');
    const [field] = fields;
    if (location.pathname !== route || fields.length !== 1 || field.value || field.closest('dialog,[role=dialog]')) {
      keep();
      return;
    }
    if (input.value) {
      field.value = input.value;
      field.setSelectionRange(input.selectionStart, input.selectionEnd, input.selectionDirection);
      typed(field);
    }
    // Move focus before removing the old editor so the keyboard stays up.
    // preventScroll also leaves a long textarea showing its first line.
    if (active) field.focus({preventScroll:true});
    if (input.value) {
      const range = input.scrollHeight - input.clientHeight;
      const atEnd = input.selectionStart === input.value.length;
      const fraction = range > 0 ? input.scrollTop / range : 0;
      field.scrollTop = (field.scrollHeight - field.clientHeight) * (atEnd ? 1 : fraction);
    }
    close();
    if (matchMedia('(prefers-reduced-motion: no-preference)').matches) {
      field.animate([{opacity:.65, translate:'0 4px'}, {opacity:1, translate:'0 0'}],
        {duration:160, easing:'cubic-bezier(.2,.8,.2,1)'});
    }
  };
  input.addEventListener('compositionstart', () => { composing = true; });
  input.addEventListener('compositionend', () => {
    composing = false;
    queueMicrotask(handoff);
  });
  return {
    get pending() { return !closed && (composing || !!input.value); },
    get focused() { return document.activeElement === input; },
    waiting(state) {
      if (closed) return false;
      ready = false;
      panel.classList.remove('local');
      copy.hidden = dismiss.hidden = true;
      status.textContent = state === 'loading' ? 'Loading workspace keys…' : 'Connecting…';
      if (!panel.isConnected) {
        page.before(panel);
        if (document.activeElement === document.body && !matchMedia('(pointer:coarse)').matches) {
          input.focus({preventScroll:true});
        }
      }
      return true;
    },
    failed() { if (!closed) keep(); },
    shown(app) {
      if (closed || panel.classList.contains('local')) return;
      if (!assistant(app)) return keep();
      ready = true;
      handoff();
    },
  };
}

// A field can name a default action without a form or a visible submit button.
// Leave line breaks, completion keystrokes and native forms to the browser.
export function fieldSubmissions(page, act, composing) {
  page.addEventListener('focusin', event => {
    const field = event.target;
    if (field.matches?.('textarea[data-w="RichInput"][data-submit]')) followDraftEnd(field);
  });
  page.addEventListener('keydown', event => {
    if (event.key !== 'Enter' || event.defaultPrevented || event.isComposing || composing()
      || event.keyCode === 229 || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
    const field = event.target;
    if (!field.matches?.('textarea[data-submit],input[data-submit]') || field.readOnly
      || field.matches(':disabled,[aria-disabled=true]') || !field.dataset.submit) return;
    event.preventDefault();
    if (!event.repeat) act(field, 'activate', null, field.dataset.submit);
  });
}

function start() {
  const config = JSON.parse(document.getElementById('tilo-page-config').textContent);
  const page = document.getElementById('tilo-page');
  const conversations = followConversations(page);
  const results = conversationResults(page, config.address);
  const style = document.getElementById('tilo-page-css');
  const base = `/w/${config.address.workspace}` + (config.address.app ? `/${config.address.app}` : '');
  // Where this host's own routes are reached over HTTP: its public origin, which the page asks
  // who its person is (the site's modules) and what waits for them to approve.
  const peer = typeof config.peer === 'string' && config.peer ? config.peer : null;
  // The workspace this page is, as the entry that handed the browser over
  // named it: an address carries no name.
  let workspaceName = null;
  try {
    const kept = JSON.parse(sessionStorage.getItem('tilo-page-workspace') ?? 'null');
    if (kept && kept.workspace === config.address.workspace && kept.name) {
      workspaceName = kept.name;
      document.documentElement.dataset.workspace = workspaceName;
    }
  } catch { /* none kept */ }
  let link = null;
  // The device the page's session is in as, which signs its acts.
  let signer = null;
  let composing = false;
  let unanswered = 0;
  let lastSelection = '';
  // Whether the page answers a Back or Forward of the browser's rather than
  // the person.
  let restoring = true;
  // The app's name, which a page with something open title-cases with what is open.
  let appTitle = config.address.app;
  const settled = new Map();
  // What was asked and not answered yet, in the order it was sent: an ask the
  // server answered by opening the document again is sent again.
  const sent = [];

  // ---- The page's call ----
  // A view that shows a call asks the browser to carry it: its microphone, camera, screen and
  // the workspace's live session are here, not where the view is laid out. The peer is opened
  // the first time a view asks, as this browser's certified device, and its voice is the
  // browser's own call (web/voice-peer.mjs, web/voice.mjs). A step this browser cannot carry is
  // refused in its own words, never left unanswered.
  let callPeer = null;

  let callDriver = null;
  // What the call last said, and whose page this is: what the tiles it stands in wear.
  let callStatus = null;
  let callMe = null;

  /** The tiles the server marks with the live picture they show: a call's, which the browser
   * decodes for itself. */
  const callTiles = () => [...page.querySelectorAll('[data-live]')];

  /** `frame` drawn in every tile that stands at `person`'s `source`, as the call decoded it. */
  const drawCallPicture = (draw, person, source, frame) => {
    const at = `tilo-live://call/${person}/${source}`;
    for (const tile of callTiles()) {
      if (tile.dataset.live !== at) continue;
      const canvas = tile.querySelector('canvas.tilo-call-picture');
      if (!canvas || !draw(canvas, frame)) continue;
      // The picture stands there now: the face under it steps away.
      tile.dataset.picture = '';
    }
  };

  /** What the call's tiles wear now: the ring of whoever is talking, and whose microphone is
   * off. It follows the call's own status, which reaches the page the moment it moves. */
  const paintCallTiles = () => {
    const speaking = new Set(callStatus?.speaking ?? []);
    const muted = new Set();
    for (const roster of callStatus?.rosters ?? []) for (const person of roster.muted ?? []) muted.add(person);
    if (callMe && callStatus?.muted) muted.add(callMe);
    for (const tile of callTiles()) {
      const person = (tile.dataset.live ?? '').slice('tilo-live://call/'.length).split('/')[0];
      tile.toggleAttribute('data-speaking', speaking.has(person));
      tile.toggleAttribute('data-muted', muted.has(person));
    }
  };
  // One bootstrap at a time, and the steps in the order the view asked for them: a join before
  // the watch that reads it.
  let callsStarted = null;
  let callQueue = Promise.resolve();
  const answerCall = answer => {
    if (!link) return;
    link.send({call_result: answer}).catch(() => {
      page.dataset.callsLost = String(Number(page.dataset.callsLost ?? 0) + 1);
    });
  };
  // What this page's call counted, as the browser's own call keeps it (`web/voice.mjs`'s
  // `stats()`): the frames it heard and sent and the pictures it received. A walk that has to
  // know a call was carried reads these rather than what the call drew. Null until a view asks
  // the page for its call, and after the page is left (pagehide closes it).
  globalThis.tiloCallStats = () => {
    try { return callPeer?.voice?.call?.stats?.() ?? null; } catch { return null; }
  };
  // Calling, pairing and answering a program all use this browser's one
  // certified session. connectPeer owns the profile key and releases it on abort.
  let connecting = null;
  let lifetime = null;
  const certifiedPeer = () => {
    if (connecting) return connecting;
    lifetime = new AbortController();
    const {signal} = lifetime;
    connecting = (async () => {
      const origin = peer ?? config.link.origin;
      const {chosenDisplayName, keptMembership} = await siteModule('workspaces.mjs');
      const membership = keptMembership({host: {origin}});
      if (!membership?.userPublicKey) throw new Error('This browser kept no membership here.');
      const {connectPeer, identityProfile} = await siteModule('peer.mjs');
      const profile = identityProfile({userPublicKey: membership.userPublicKey}, origin);
      signal.throwIfAborted();
      return connectPeer({origin, workspace: config.address.workspace,
        userPublicKey: membership.userPublicKey, profile, signal, live: true,
        displayName: chosenDisplayName(membership.userPublicKey) ?? '', requireExistingCertificate: true});
    })().catch(error => {
      if (!signal.aborted) connecting = null;
      throw error;
    });
    return connecting;
  };
  const pageCalls = () => {
    callsStarted ??= (async () => {
      callPeer = await certifiedPeer();
      const {createPageCalls} = await siteModule('page-calls.mjs');
      const {drawPicture} = await siteModule('voice-video.mjs');
      callDriver = createPageCalls({
        peerVoice: callPeer.voice,
        send: answerCall,
        // The call's pictures are decoded here: each frame is drawn where the tiles the view
        // shows stand, which the server marked with the live address they show.
        paint: (person, source, frame) => drawCallPicture(drawPicture, person, source, frame),
        onStatus: (status, me) => {
          callStatus = status;
          callMe = me;
          paintCallTiles();
        },
      });
      return callDriver;
    })().catch(error => {
      // Tried once: a page that cannot carry a call says so to each step, rather than opening a
      // peer again on every one.
      console.warn('calls: the page could not open its call', error);
      return null;
    });
    return callsStarted;
  };
  const carryCall = step => {
    const unopened = callsStarted ? null : answeredInNoCall(step);
    if (unopened) {
      answerCall(unopened);
      return;
    }
    callQueue = callQueue
      .then(() => pageCalls())
      .then(driver => {
        if (driver) {
          driver.apply(step);
        } else {
          answerCall({
            request_id: step.request_id,
            answer: {refused: 'This browser cannot carry the call here.'},
          });
        }
      })
      .catch(error => console.warn('calls: the page could not carry a step', error));
  };
  const closeCalls = () => {
    callDriver?.dispose();
    callDriver = null;
    callStatus = null;
    callMe = null;
    callPeer = null;
    callsStarted = null;
    lifetime?.abort();
    connecting = null;
  };
  addEventListener('pagehide', closeCalls);

  followVisibleViewport(window);
  const draft = openingDraft(page, config.address, field => typed(field));
  const say = (state, problem = null) => {
    page.dataset.state = state;
    page.replaceChildren();
    if (state === 'opening' || state === 'loading') {
      if (draft?.waiting(state)) return;
      const wrap = document.createElement('div');
      wrap.className = 'tilo-state-wait';
      const spin = document.createElement('span');
      spin.className = 'tilo-state-spinner';
      spin.setAttribute('aria-hidden', 'true');
      const label = document.createElement('span');
      const appName = config.address?.app
        ? config.address.app[0].toUpperCase() + config.address.app.slice(1)
        : 'workspace';
      label.textContent = state === 'loading' ? 'Loading workspace keys…' : `Opening ${appName}…`;
      wrap.append(spin, label);
      page.append(wrap);
      return;
    }
    draft?.failed();
    const info = typeof problem === 'string'
      ? describePageProblem('unknown', {refusal: {unavailable: problem}, address: config.address, link: config.link, base: entryBase()})
      : (problem ?? describePageProblem('unknown', {address: config.address, link: config.link, base: entryBase()}));
    const card = document.createElement('section');
    card.className = 'tilo-state';
    card.setAttribute('role', 'alert');
    card.innerHTML = '<svg class="tilo-state-mark" aria-hidden="true" viewBox="0 0 100 100" width="36" height="36"><path class="side" d="M10.98 31.85Q10.98 27.97 14.4 26.12L20.26 22.97Q24.84 20.51 24.84 25.71L24.84 74.29Q24.84 79.49 20.26 77.03L14.4 73.88Q10.98 72.03 10.98 68.15Z"/><path class="side" d="M89.02 31.85Q89.02 27.97 85.6 26.12L79.74 22.97Q75.16 20.51 75.16 25.71L75.16 74.29Q75.16 79.49 79.74 77.03L85.6 73.88Q89.02 72.03 89.02 68.15Z"/><rect class="core" x="29" y="16" width="42" height="68" rx="6"/></svg>';
    const h1 = document.createElement('h1');
    h1.textContent = info.heading;
    const body = document.createElement('p');
    body.textContent = info.body;
    card.append(h1, body);
    if (info.actions?.length) {
      const actions = document.createElement('div');
      actions.className = 'tilo-state-actions';
      for (const act of info.actions) {
        if (act.href) {
          const a = document.createElement('a');
          a.className = `tilo-state-btn${act.primary ? ' tilo-state-primary' : ''}`;
          a.href = act.href;
          a.textContent = act.label;
          if (act.action === 'browser_peer') {
            a.addEventListener('click', () => {
              rememberBrowserPeerWorkspace(config.address.workspace);
            });
          }
          actions.append(a);
        } else {
          const btn = document.createElement('button');
          btn.type = 'button';
          btn.className = `tilo-state-btn${act.primary ? ' tilo-state-primary' : ''}`;
          btn.textContent = act.label;
          if (act.action === 'retry') btn.addEventListener('click', () => {
            delete page.dataset.refused;
            say('opening');
            void connect();
          });
          actions.append(btn);
        }
      }
      card.append(actions);
    }
    if (info.details) {
      const details = document.createElement('details');
      details.className = 'tilo-state-details';
      const summary = document.createElement('summary');
      summary.textContent = 'Technical details';
      const pre = document.createElement('pre');
      pre.textContent = info.details;
      const copy = document.createElement('button');
      copy.type = 'button';
      copy.className = 'tilo-state-copy';
      copy.textContent = 'Copy details';
      copy.addEventListener('click', () => {
        navigator.clipboard?.writeText?.(info.details).then(
          () => { copy.textContent = 'Copied'; },
          () => { copy.textContent = 'Copy failed'; },
        );
      });
      details.append(summary, pre, copy);
      card.append(details);
    }
    page.append(card);
  };

  // The person's own actions, which only this browser can run: the root lives
  // here (`identity.mjs`), so the passkey ceremony happens in the page,
  // inside the person's press, and the host keeps no part of it. A row is
  // drawn disabled and offered once the page's own module and runtime are in,
  // so the passkey sheet follows the press at once.
  let browserKept = null;
  const browserKeptNow = () => (browserKept ??= siteModule('identity.mjs').then(async (id) => {
    const person = await id.browserIdentity({create: false});
    const wraps = person?.envelope?.wraps ?? [];
    return {passkey: wraps.some(wrap => wrap.kind === 'passkey'), kept: wraps.length > 0};
  }).catch((error) => { browserKept = null; throw error; }));
  // The site that handed this browser over, from the page's own address
  // (`<entry>w/<workspace>[/<app>]`): where a person signed in here goes next.
  const entryBase = () => {
    const at = location.pathname.indexOf('/w/');
    return at < 0 ? '/' : location.pathname.slice(0, at + 1);
  };
  const fallbackKey = `tilo-browser-peer-fallback:${config.address.workspace}`;
  const FALLBACK_LOOP_WINDOW_MS = 10_000;
  // Automatically hand over to browser-as-peer when the server cannot render
  // this page (store-only E2EE copy, app not hosted here, no WebTransport, or
  // non-WebCrypto device key), guarding only against rapid redirect loops.
  // Uses clean canonical `#/w/…` URLs — never a query param.
  const tryBrowserPeerFallback = reason => {
    if (draft?.pending) return false;
    const now = Date.now();
    try {
      const prev = Number(sessionStorage.getItem(fallbackKey));
      if (Number.isFinite(prev) && prev > 0 && now - prev < FALLBACK_LOOP_WINDOW_MS) return false;
      sessionStorage.setItem(fallbackKey, String(now));
    } catch { /* No storage: still allow one hand-off. */ }
    rememberBrowserPeerWorkspace(config.address.workspace);
    location.replace(browserPeerUrl(config.address, {base: entryBase()}));
    return true;
  };
  // Prevent the returning fast path on `/` from bouncing straight back here
  // when this browser needs to re-authenticate.
  const markFastServerSkip = () => {
    try { sessionStorage.setItem('tilo-fast-server-skip', '1'); } catch { /* ignore */ }
  };
  // What the page says of the browser's own actions: under the search bar,
  // where a person reads it.
  const sayOnPage = (words, state) => {
    let said = page.querySelector('[data-browser-status]');
    if (!said) {
      said = document.createElement('p');
      said.dataset.browserStatus = '';
      said.className = 'tilo-search-notice';
      said.setAttribute('role', 'status');
      const anchor = page.querySelector('.tilo-search-bar') ?? page.firstElementChild;
      if (anchor) anchor.after(said); else page.prepend(said);
    }
    said.textContent = words ?? '';
    if (state) said.dataset.state = state; else delete said.dataset.state;
  };
  // A link the workspace answered for one press to hand over (a row that copies it): the page
  // writes it to the clipboard, and where the browser takes no write, the notice itself shows it
  // to copy by hand. One link is written once, however often the page is patched.
  let copiedLink = null;
  const copyOffered = () => {
    const link = page.querySelector('.tilo-search-notice[data-copy]')?.dataset.copy;
    if (!link || link === copiedLink) return;
    copiedLink = link;
    if (!navigator.clipboard?.writeText) {
      sayOnPage('Copy the invite link above to hand it on.', 'failed');
      return;
    }
    navigator.clipboard.writeText(link).then(
      () => sayOnPage('An invite link is on your clipboard.'),
      () => sayOnPage('Copy the invite link above to hand it on.', 'failed'));
  };
  // Where a card opens: under the search bar, over the rows it is about.
  const anchorCard = card => {
    const anchor = page.querySelector('.tilo-search-bar') ?? page.firstElementChild;
    if (anchor) anchor.after(card); else page.prepend(card);
  };
  const pairButton = (text, onClick) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = text;
    if (onClick) button.addEventListener('click', onClick);
    return button;
  };
  // The person's own devices, under the rows: `Connect an agent or computer`
  // hands the tab to the site's own setup (the press below writes what the
  // first screen reads: the person asked for it, and the workspace the agent
  // is set up in), and `Pair a new device` makes the link another browser
  // opens to become one of theirs.
  const showDevices = () => {
    page.querySelector('[data-devices]')?.remove();
    const card = document.createElement('section');
    card.className = 'tilo-devices';
    card.dataset.devices = '';
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-label', 'Devices and access');
    const heading = document.createElement('h2');
    heading.textContent = 'Devices and access';
    const lead = document.createElement('p');
    lead.textContent = 'This workspace is on every browser and computer you sign in on, and your agent reaches it from the computer you set up.';
    const connect = pairButton('Connect an agent or computer');
    connect.dataset.setup = new URL(entryBase(), location.href).href;
    const pair = pairButton('Pair a new device', () => {
      pair.disabled = true;
      pairDevice().catch(error => {
        sayOnPage('Couldn’t start device pairing. Try again.', 'failed');
        console.warn('pairing:', error);
      }).finally(() => { pair.disabled = false; });
    });
    const inBrowser = pairButton('Switch to local mode', () => {
      try { localStorage.setItem(PEER_PREFERENCE_KEY, 'browser'); } catch { /* ignore */ }
      rememberBrowserPeerWorkspace(config.address.workspace);
      location.assign(browserPeerUrl(config.address, {base: entryBase()}));
    });
    const close = pairButton('Close', () => card.remove());
    card.append(heading, lead, connect, pair, inBrowser, close);
    anchorCard(card);
  };
  // A pairing sheet, under the rows: what the person does with the link the
  // workspace made, and the ask about the device that opened it.
  const pairCard = (kind, title) => {
    page.querySelector(`[data-pair=${kind}]`)?.remove();
    const card = document.createElement('section');
    card.className = 'tilo-pair';
    card.dataset.pair = kind;
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-label', title);
    card.append(Object.assign(document.createElement('h2'), {textContent: title}));
    anchorCard(card);
    return card;
  };
  const pairLine = text => {
    const line = document.createElement('p');
    line.textContent = text;
    return line;
  };
  const pairActions = buttons => {
    const row = document.createElement('div');
    row.className = 'tilo-pair-actions';
    row.append(...buttons);
    return row;
  };
  const showPairLink = ({link: pairLink, expiresAt}) => {
    const card = pairCard('link', 'Pair a new device');
    const input = document.createElement('input');
    Object.assign(input, {readOnly: true, spellcheck: false, autocomplete: 'off', value: pairLink});
    input.setAttribute('aria-label', 'Pairing link');
    const done = () => card.remove();
    const copy = pairButton('Copy link', () => {
      const writing = navigator.clipboard?.writeText(pairLink);
      const select = () => { input.focus(); input.select(); };
      if (writing) writing.then(() => { copy.textContent = 'Copied'; }, select);
      else select();
    });
    const minutes = Math.max(1, Math.round((expiresAt - Date.now()) / 60000));
    card.append(
      pairLine(`Open this link on the device you are adding, or paste it into Tilo there. It works once, for ${minutes} minute${minutes === 1 ? '' : 's'}.`),
      input,
      pairLine('The device shows a code, and this page asks you before it is let in.'),
      pairActions([copy, pairButton('Close', done)]));
    copy.focus();
    return {close: done};
  };
  const askPairing = (request, decide) => {
    const card = pairCard('ask', 'A device asks to be you');
    card.setAttribute('role', 'alertdialog');
    const code = request.pairingCode ?? '';
    const detail = pairLine(`${request.label || 'A browser'} asks to become one of your devices. It shows the code ${code}.`);
    const problem = pairLine('');
    problem.hidden = true;
    problem.setAttribute('role', 'alert');
    const done = () => card.remove();
    const decline = pairButton('Decline', () => { decide(false).catch(() => {}).finally(done); });
    const approve = pairButton(`Approve ${code}`, () => {
      approve.disabled = true;
      decline.disabled = true;
      decide(true).then(() => {
        detail.textContent = `${request.label || 'The device'} is one of your devices now.`;
        setTimeout(done, 1500);
      }, error => {
        console.warn('pairing approval:', error);
        problem.hidden = false;
        problem.textContent = 'Couldn’t approve this device. Try again.';
        approve.disabled = false;
        decline.disabled = false;
      });
    });
    card.addEventListener('keydown', event => { if (event.key === 'Escape') done(); });
    card.append(detail, problem, pairActions([decline, approve]));
    decline.focus();
    return {close: done};
  };
  // Pair a new device: the link its browser opens is made on the person's
  // ticket actions by their root, which stays in this browser; only this page
  // answers the device that logs in with it (`deviceLinks`, identity-actions.mjs).
  const pairDevice = async () => {
    const id = await siteModule('identity.mjs');
    const person = await id.browserIdentity({create: false});
    if (!person?.userPublicKey) {
      sayOnPage('This browser is not you yet, so it cannot pair another device.', 'failed');
      return;
    }
    const base = new URL(entryBase(), location.href).href;
    const host = await id.approvalHost(peer ?? new URL(base).origin);
    const pairing = id.deviceLinks({host, peer: await certifiedPeer(), root: person,
      workspace: () => config.address.workspace, name: () => workspaceName,
      link: secret => `${base}#/w/${config.address.workspace}?pair=${secret}`,
      origin: peer, site: new URL(base).origin});
    const {createIdentityActions, PAIR} = await siteModule('identity-actions.mjs');
    await createIdentityActions({identity: person, pairing, showPairLink, askPairing,
      copy: text => navigator.clipboard?.writeText(text),
      onError: error => {
        console.warn('pairing:', error);
        sayOnPage('Couldn’t start device pairing. Try again.', 'failed');
      }})
      .perform(PAIR.id);
  };
  // The card a new workspace is named in, under the rows.
  const showNewWorkspace = () => {
    page.querySelector('[data-new-workspace]')?.remove();
    const card = document.createElement('section');
    card.className = 'tilo-entry-card';
    card.dataset.newWorkspace = '';
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-label', 'New workspace');
    card.append(Object.assign(document.createElement('h2'), {textContent: 'New workspace'}));
    const label = document.createElement('label');
    label.append(Object.assign(document.createElement('span'), {textContent: 'What to call it'}));
    const input = document.createElement('input');
    Object.assign(input, {type: 'text', name: 'name', placeholder: 'Workspace name', autocomplete: 'off'});
    label.append(input);
    const problem = pairLine('');
    problem.hidden = true;
    problem.setAttribute('role', 'alert');
    const create = pairButton('Create', () => {
      const name = input.value.trim();
      if (!name) {
        problem.hidden = false;
        problem.textContent = 'Give the workspace a name.';
        return;
      }
      create.disabled = true;
      newWorkspace(name).catch(error => {
        console.warn('new workspace:', error);
        problem.hidden = false;
        problem.textContent = 'Couldn’t create this workspace. Try again.';
        create.disabled = false;
      });
    });
    card.append(label, problem, pairActions([create, pairButton('Close', () => card.remove())]));
    anchorCard(card);
    input.focus();
  };
  // Make the workspace the person named at the host, as this browser's own
  // device, and open it: a workspace of theirs beside the one they are in.
  const newWorkspace = async (name) => {
    const base = new URL(entryBase(), location.href);
    const {chooseWorkspace, hostDeviceOf, rememberEntered} = await siteModule('workspaces.mjs');
    const hostPeer = await certifiedPeer();
    const made = await hostPeer.enterOwnWorkspace({name}).catch(error => {
      throw new Error(error?.message ?? 'The host did not make the workspace.');
    });
    const hostDevice = hostDeviceOf(hostPeer.host?.hostCert);
    if (hostDevice) {
      rememberEntered(await (await siteModule('host.mjs')).loadRuntime(),
        {origin: base.origin, workspace: made.workspace, hostDevice, name: made.name || name});
    }
    chooseWorkspace({origin: base.origin, workspace: made.workspace});
    location.assign(new URL(`w/${made.workspace}`, base).href);
  };
  // The rows that wait on what this browser keeps: a person already kept with
  // a passkey has nothing to keep, and one kept at all has no reason to be
  // signed in as somebody else here. The person's own devices and workspaces
  // are theirs to open whichever way this browser reached the workspace, so
  // they are no part of the arming.
  const passkeyRows = () => [...page.querySelectorAll('[data-a=browser]')]
    .filter(row => ['keep-with-passkey', 'sign-in-with-passkey'].includes(row.dataset.browser));
  // Offer the browser's rows once the page can run them.
  const armBrowserRows = () => {
    const rows = passkeyRows();
    if (!rows.length) { delete page.dataset.browser; return; }
    if (!peer) {
      for (const row of rows) row.remove();
      page.dataset.browser = 'no-peer';
      sayOnPage('This page cannot keep you on another browser.');
      return;
    }
    browserKeptNow().then(({passkey, kept}) => {
      page.dataset.browser = kept ? 'kept' : 'ready';
      for (const row of passkeyRows()) {
        const answered = row.dataset.browser === 'keep-with-passkey' ? passkey : kept;
        if (answered) row.remove(); else row.disabled = false;
      }
    }, (error) => {
      page.dataset.browser = 'unavailable';
      sayOnPage('This page cannot keep you on another browser: the site’s own modules did not load.');
      console.warn('identity: the page’s modules did not load', error);
    });
  };
  // What a browser row's press runs, here: the ceremony is asked straight
  // from the press, so the person's answer may follow it.
  const browserAction = async (action) => {
    if (action === 'devices-and-access') { showDevices(); return; }
    if (action === 'new-workspace') { showNewWorkspace(); return; }
    for (const row of passkeyRows()) row.disabled = true;
    try {
      const id = await siteModule('identity.mjs');
      if (action === 'keep-with-passkey') {
        const person = await id.browserIdentity();
        sayOnPage('Waiting for your passkey…');
        await person.keepWithPasskey({});
        // The host keeps the envelope a browser that keeps nothing fetches:
        // the passkey alone opens nothing without it.
        await id.publishEnvelope({origin: peer, identity: person});
        browserKept = null;
        sayOnPage('A passkey now opens you on any browser.', 'kept');
        armBrowserRows();
      } else if (action === 'sign-in-with-passkey') {
        sayOnPage('Waiting for your passkey…');
        await id.signInWithPasskey({fetchEnvelope: root => id.fetchEnvelope(root, [peer])});
        // The person the passkey named is this browser's from now on: the
        // site's entry lets them in as themselves, in a workspace of theirs.
        location.assign(new URL(entryBase(), location.href).href);
      } else {
        sayOnPage('This page cannot do that.');
        armBrowserRows();
      }
    } catch (error) {
      sayOnPage(error?.code ? error.message : 'That did not work. Try again.', 'failed');
      console.warn('identity:', error);
      browserKept = null;
      armBrowserRows();
    }
  };

  const addressOf = () => {
    const rest = location.pathname.slice(base.length).replace(/^\//, '');
    return {...config.address, show: rest ? decodeURIComponent(rest) : null};
  };

  // An event the page has heard nothing back for shows the page at work,
  // quietly: the person keeps typing and clicking meanwhile. What it asked
  // and what it heard back are counted on the page, for whoever looks into a
  // page that shows a person's typing and keeps none of it.
  let working = null;
  let asked = 0;
  let heard = 0;
  const ask = (value, tries = 0, field = null) => {
    if (!link) return;
    unanswered++;
    page.dataset.asks = String(++asked);
    working ??= setTimeout(() => { page.dataset.working = ''; }, 300);
    sent.push({value, tries, field});
    link.send(value).catch(() => {
      page.dataset.asksLost = String(Number(page.dataset.asksLost ?? 0) + 1);
    });
  };
  // The app was still working on what was asked past the time the server
  // waits: it opened the document again from what the workspace holds, and
  // nothing asked of it since that request was applied. An ask cannot land
  // on a document no worker has rendered, so the page is shown again where
  // it is, quietly — the field the person is typing in keeps its text, its
  // caret and its focus — and what they asked for is asked again from there.
  // A click that opened nothing would otherwise be lost: the page shows
  // what the workspace holds, not what the person pressed.
  let redrawing = false;
  // What a reopen lost, asked again once the page is back: a click or a
  // choice in the order it was made, and for a field, only what the field
  // holds last — its earlier values are text it has since grown past, and
  // asking them again would put a shorter one over the longer.
  let redone = [];
  const lost = act => {
    if (act && (act.action?.value !== undefined || act.action?.edit !== undefined)) {
      redone = redone.filter((kept) => kept.id !== act.id);
    }
    redone.push(act);
  };
  const reopened = asked => {
    if (!link) return;
    // Why the page is shown again, for whoever looks into it.
    if (asked) page.dataset.reopened = 'asked again';
    // A page asked for again is asked for at most twice: one that keeps
    // reopening is not shown here.
    if (asked?.value?.open) {
      if (asked.tries >= 2) {
        say('refused', describePageProblem('reopened_loop', {address: config.address, link: config.link, base: entryBase()}));
        return;
      }
      ask(asked.value, asked.tries + 1);
      return;
    }
    if (asked?.value?.act) lost(asked.value.act);
    if (redrawing) return;
    redrawing = true;
    ask({open: addressOf()});
  };
  const caughtUp = () => {
    if (unanswered > 0) return;
    clearTimeout(working);
    working = null;
    delete page.dataset.working;
  };

  const numberOf = element => Number(element.closest('[data-p]')?.dataset.p);

  // An act on an app's page goes signed by the device this page is in as: whose the change it
  // makes is. Acts are signed one after another, so they are asked in the order they were made.
  let signing = Promise.resolve();
  // The app the page's acts are signed for, by its id, as the page whole last named it: none on a
  // page whose acts carry no call (the search, the front page before its desktop drew).
  let signsFor = '';
  const act = (element, action, field = null, target = element.dataset.t ?? null) => {
    const id = numberOf(element);
    if (!Number.isFinite(id)) return;
    if (action === 'activate') pressed = askedOf(element);
    const asked = {id, target, action};
    const by = signer;
    const app = signsFor;
    if (!app || !by) { ask({act: asked}, 0, field); return; }
    // The call the control runs, as the page says (`data-c`), is signed with the press: the
    // device lets the press make that call as the person, and no other.
    const call = element.dataset.c;
    const signs = call ? {...asked, call} : asked;
    signing = signing.then(async () => {
      const signed = await signedAct(by, config.address.workspace, app, signs).catch(error => {
        console.warn('page: signing an act', error);
        return null;
      });
      ask({act: signed ? {...asked, signed} : asked}, 0, field);
    });
  };

  // What the person last pressed to run, by its fields' names (none for a row of its own): a
  // change the page's host asks this browser to sign is signed only for a run that asks exactly
  // that, as a device signs nothing it did not ask for.
  let pressed = null;
  const askedOf = element => Object.fromEntries([...(element.closest('form')?.querySelectorAll('input[name]') ?? [])]
    .map(input => [input.name, input.value.trim()]));
  const signedAsks = new Set();
  // The page's host ran what the person asked, and the workspace answered that its change is this
  // browser's device's to sign: signed here, with the device's own key, and handed back.
  const signAsked = () => {
    const asking = page.querySelector('[data-sign]');
    if (!asking || !signer) return;
    const {sign: facts, signRequest: request} = asking.dataset;
    const asked = JSON.parse(request);
    if (signedAsks.has(asked.invocation)) return;
    signedAsks.add(asked.invocation);
    const answer = value => ask({act: {id: numberOf(asking), target: null, action: {value: JSON.stringify(value)}}});
    const by = signer;
    const {signed: _, ...named} = asked.argument?.Json ?? {};
    const theirs = pressed && Object.keys(named).length === Object.keys(pressed).length
      && Object.entries(named).every(([name, value]) => String(value) === pressed[name] || value === Number(pressed[name]));
    if (!theirs) { answer({refused: 'this browser signs only the change you asked for here.'}); return; }
    siteModule('host.mjs')
      .then(({loadRuntime}) => loadRuntime('peer'))
      .then(runtime => runtime.signAskedChange(request, facts, by.certificate, by))
      .then(signed => answer({signed: JSON.parse(signed)}), error => {
        console.warn('page: signing a change', error);
        answer({refused: `this browser did not sign the change: ${error?.message ?? error}`});
      });
  };

  // The page's host asks this browser to sign a read or a write of the person's own desktop, which
  // it carries to their devices: signed only when it is exactly such a call ([`signedOwnRecord`]),
  // and answered either way, so the host stops waiting.
  const signOwnRecord = asked => {
    const answer = answer => link?.send({own_record_signed: {request_id: asked.request_id, answer}}).catch(() => {});
    const by = signer;
    if (!by) { answer({refused: 'this browser holds no key of yours to sign with.'}); return; }
    signing = signing.then(async () => {
      try {
        answer({signed: await signedOwnRecord(by, config.address.workspace, asked)});
      } catch (error) {
        console.warn('page: signing a call on the own desktop', error);
        answer({refused: `this browser did not sign the call: ${error?.message ?? error}`});
      }
    });
  };

  const editing = element => element?.matches?.('input,textarea,[contenteditable]') ?? false;
  const valueOf = element => (element.matches('input,textarea') ? element.value : element.innerText.replace(/\n$/, ''));
  const keyOf = element => element.dataset.p ? `[data-p="${element.dataset.p}"]`
    : element.dataset.block ? `[data-block="${CSS.escape(element.dataset.block)}"]` : null;

  // What the person typed: a document's text is asked as they write it, since
  // the workspace keeps it as it lands. The search field is asked what they
  // have settled on, one ask at a time: the workspace answers a typed word by
  // searching it, so a letter-by-letter stream asked it once per letter, and
  // the rows for the word a person was looking for waited behind every one of
  // them. What they type while an ask is out waits for its answer and goes as
  // one ask then.
  const TYPING_PAUSE = 150;
  const typing = new Map();
  /** What each search field has out, and what it holds meanwhile. */
  const searching = new Map();
  const typed = element => {
    syncSlider(element);
    if (element.dataset?.t !== 'search') { act(element, {value: valueOf(element)}); return; }
    clearTimeout(typing.get(element));
    typing.set(element, setTimeout(() => askSettled(element), TYPING_PAUSE));
  };
  const askSettled = element => {
    typing.delete(element);
    const held = searching.get(element) ?? {asked: null, out: false, next: null};
    const value = valueOf(element);
    if (held.out) { held.next = value; searching.set(element, held); return; }
    if (held.asked === value) return;
    held.asked = value;
    held.out = true;
    held.next = null;
    searching.set(element, held);
    act(element, {value}, element);
  };
  /** The answer to what `field` asked: what the person typed since is asked now,
   * once, if it differs from what they were answered. */
  const settledAnswer = field => {
    const held = searching.get(field);
    if (!held?.out) return;
    held.out = false;
    const next = held.next;
    held.next = null;
    if (next !== null && next !== held.asked) askSettled(field);
  };

  // A document's editable blocks are edited in place, as the person's text.
  const editable = root => {
    resourceLinks(root, config.address.workspace);
    for (const block of root.querySelectorAll('[data-a=edit]')) block.contentEditable = 'plaintext-only';
  };

  // Replace `old` with `fresh`, keeping the field being typed in where it is:
  // the same element, so its caret, its composition and its undo stay.
  const morph = (old, fresh, active) => {
    if (old === active) {
      sameAttributes(old, fresh);
      syncSlider(old);
      settled.set(old, fresh.matches('input,textarea') ? fresh.value : fresh.textContent);
      return;
    }
    const keep = [...old.children].find(child => child.contains(active));
    const key = keep && keyOf(keep);
    const kept = key && [...fresh.children].find(child => child.matches(key));
    if (!kept) {
      old.replaceWith(fresh);
      return;
    }
    sameAttributes(old, fresh);
    for (const child of [...old.childNodes]) if (child !== keep) child.remove();
    const children = [...fresh.childNodes];
    const at = children.indexOf(kept);
    keep.before(...children.slice(0, at));
    keep.after(...children.slice(at + 1));
    morph(keep, kept, active);
  };

  const element = id => page.querySelector(`[data-p="${id}"]`);
  const fromHtml = html => {
    const template = document.createElement('template');
    template.innerHTML = html;
    editable(template.content);
    return template.content.firstElementChild;
  };

  // Each step in order: an element replaced, put in as a child at its place, or taken out. What
  // comes or goes is the one element, so everything else stays the element the browser holds,
  // with its scroll, its focus and the motion it is in.
  const patch = patches => {
    const active = document.activeElement;
    for (const step of patches) {
      if (step.replace) {
        const old = element(step.replace.id);
        if (!old) continue;
        const fresh = fromHtml(step.replace.html);
        if (editing(active) && old.contains(active)) morph(old, fresh, active);
        else replacePageElement(old, fresh);
      } else if (step.insert) {
        const parent = element(step.insert.parent);
        if (!parent) continue;
        parent.insertBefore(fromHtml(step.insert.html), parent.children[step.insert.at] ?? null);
      } else if (step.remove) {
        element(step.remove.id)?.remove();
      }
    }
    reconcile();
    focusAsked();
    follow();
    armBrowserRows();
    signAsked();
    copyOffered();
    // An element the patch brought in is new: it wears what the call says now, and its canvas
    // gets the next frame.
    paintCallTiles();
  };

  // Where the view puts the focus (a new note's title), the page does too.
  // The element's number is the same for the title of every note, so what
  // was asked for before says nothing about a note opened since: the view's
  // focus is taken whenever the person is not already in a field of their
  // own. A title nobody's caret reached takes no typing, and the keys a
  // person types land on the app's shortcuts instead.
  const focusAsked = () => {
    // A field a patch brought in to be typed in (the first of an action's
    // fields) goes before the view's own.
    const focus = page.querySelector('[data-focus]')?.dataset.focus ?? null;
    const focused = page.querySelector('[autofocus]') ?? (focus && page.querySelector(`[data-p="${focus}"]`));
    if (!focused || !editing(focused) || document.activeElement === focused) return;
    const active = document.activeElement;
    if (draft?.focused || active?.closest('.tilo-result') || (active && page.contains(active) && editing(active))) return;
    focused.focus({preventScroll: true});
  };

  // The thing the view has open (the selected note) is the page's address:
  // what the person opened is a step Back returns from; what Back, Forward or
  // the first load showed only names where the page now is.
  const follow = () => {
    const selected = page.querySelector('[data-a=activate][data-t][aria-selected=true]');
    const target = selected?.dataset.t;
    // What the person has open names the tab and the step history keeps, as a
    // window's title does: two notes are two tabs, and Back names each one.
    const name = selected && (selected.getAttribute('aria-label') || selected.innerText.split('\n')[0].trim());
    const title = name ? `${name} — ${appTitle}` : appTitle;
    const renamed = title !== document.title;
    if (renamed) document.title = title;
    const url = target ? `${base}/${encodeURIComponent(target)}` : location.pathname;
    const changed = url !== location.pathname;
    if (changed) {
      results?.hide();
      if (restoring || history.state?.result || window.frameElement?.closest('.tilo-result')) {
        history.replaceState(history.state?.result ? {tilo:true} : history.state, '', url);
      } else history.pushState({tilo: true}, '', url);
    }
    if ((changed || (renamed && name)) && window.frameElement?.closest('.tilo-result')) {
      window.frameElement.dispatchEvent(new CustomEvent('tilo-view-change', {detail:name || appTitle}));
    }
    restoring = false;
    results?.refresh();
    conversations(location.pathname);
  };

  const copies = readingCopies(page, words => sayOnPage(words, 'error'));

  // Once nothing typed waits for its answer, a field shows what the server
  // holds: another person's edit, or what the app made of the typing.
  const reconcile = () => {
    copies.reconcile();
    if (composing || unanswered > 0) return;
    for (const [field, value] of settled) {
      settled.delete(field);
      if (!field.isConnected || valueOf(field) === value) continue;
      if (field.matches('input,textarea')) {
        field.value = value;
        syncSlider(field);
      } else field.textContent = value;
    }
  };

  // The field the person is typing in, its text and the caret's place: a page
  // that replaces itself under them puts them back as they were, so no key
  // they pressed is lost.
  const typingHeld = () => {
    const active = document.activeElement;
    const key = active && page.contains(active) && editing(active) && keyOf(active);
    if (!key) return null;
    return {key, value: valueOf(active), start: active.selectionStart, end: active.selectionEnd};
  };
  const typingBack = held => {
    const field = held && page.querySelector(held.key);
    if (!field) return;
    if (field.matches('input,textarea')) {
      field.value = held.value;
      syncSlider(field);
      if (held.start != null) field.setSelectionRange(held.start, held.end);
    } else {
      field.textContent = held.value;
    }
    field.focus({preventScroll: true});
  };

  // The view lays itself out at the page's size, as a window does at its own, so where its
  // widgets stand is where the page shows them: told when the page is shown and when the
  // browser's window changes size.
  let sized = null;
  let sizing = null;
  const resized = () => {
    const width = page.clientWidth || innerWidth;
    const height = page.clientHeight || innerHeight;
    const said = `${width}x${height}`;
    if (said === sized || !width || !height) return;
    sized = said;
    ask({act: {id: 0, target: null, action: {resize: {width, height}}}});
  };
  const paneSize = new ResizeObserver(resized);
  addEventListener('resize', () => {
    clearTimeout(sizing);
    sizing = setTimeout(resized, 150);
  });

  // The appearance the browser asks for: a page follows it, as a window follows the system it
  // runs on. The view draws its own colours, so the page says which look it is, and the view
  // comes back whole in that look; a person who changes it while reading gets the same page.
  const darkLook = () => globalThis.matchMedia?.('(prefers-color-scheme: dark)').matches ?? true;
  let toldLook = null;
  const tellLook = () => {
    const now = darkLook();
    if (toldLook === now) return;
    toldLook = now;
    ask({appearance: {dark: now}});
  };
  globalThis.matchMedia?.('(prefers-color-scheme: dark)')
    ?.addEventListener?.('change', () => { if (toldLook !== null) tellLook(); });

  const show = ({title, css, body, app}) => {
    const held = typingHeld();
    signsFor = app ?? '';
    appTitle = title;
    // The workspace's own page is named by the workspace; an app's by the app,
    // and by what is open in it (`follow`).
    document.title = config.address.app === '' && workspaceName ? workspaceName : title;
    style.textContent = css;
    delete page.dataset.state;
    page.innerHTML = body;
    editable(page);
    focusAsked();
    typingBack(held);
    sized = null;
    paneSize.disconnect();
    if (results) paneSize.observe(page);
    resized();
    paintCallTiles();
    // Shown again under a field being typed in: its text is sent from here,
    // so what the person wrote lands on the document they are looking at.
    const kept = held && page.querySelector(held.key);
    if (kept && (kept.dataset.a === 'value' || kept.dataset.a === 'edit')) typed(kept);
    follow();
    draft?.shown(app);
    armBrowserRows();
    copyOffered();
    // The view came whole: the page asks for the look this browser reads pages in, if it has
    // not been drawn in it yet.
    tellLook();
    // The page says it arrived, as the entry it came from did: what a tool
    // waits for is the same marker on either.
    try {
      sessionStorage.removeItem(fallbackKey);
      sessionStorage.removeItem(`tilo-page-reauth:${config.address.workspace}`);
    } catch { /* ignore */ }
    document.documentElement.dataset.arrival = 'done';
    if (!performance.getEntriesByName('tilo-page-shown').length) performance.mark('tilo-page-shown');
  };

  const answered = answer => {
    if (answer === 'loading') { say('loading'); return; }
    // A call step is the server's own question, not the answer to one the page asked: it keeps
    // the queue of asks where it is.
    if (answer?.call) { void carryCall(answer.call); return; }
    // So is a call on the person's own desktop the page's host asks this browser to sign.
    if (answer?.sign_own_record) { signOwnRecord(answer.sign_own_record); return; }
    // What the person's devices show now, as the record of them holds it: raised as browser
    // notifications while the page is not in front, and taken away as they leave it.
    if (answer?.notices) {
      page.dataset.notices = String(answer.notices.length);
      noticesShown?.follow(answer.notices);
      return;
    }
    page.dataset.answers = String(++heard);
    if (answer.changed) { restoring = true; patch(answer.changed); return; }
    unanswered = Math.max(0, unanswered - 1);
    const asked = sent.shift();
    caughtUp();
    // A search field with an ask out hears its answer here: what the person
    // typed since goes as the next ask, one at a time.
    if (asked?.field) settledAnswer(asked.field);
    // Its document was opened again past a slow request: nothing the ask did
    // was applied, so the page is shown again where it is and what the person
    // did is asked again from there. Anything else the page refused is the
    // page saying it cannot do this now, which the person is told rather than
    // left with typing that was never kept.
    if (answer.refused?.reopened) {
      reopened(asked);
      return;
    }
    if (answer.shown) {
      redrawing = false;
      // A page whole that is not the answer to the look is a window's first draw: the page asks
      // for the look again, whatever the page before it was drawn in.
      if (!asked?.value?.appearance) toldLook = null;
      show(answer.shown);
      // What a reopen lost is asked again, in the order it was asked, now
      // that the page is back where the person left it.
      const again = redone;
      redone = [];
      for (const act of again) ask({act});
    } else if (answer.patched) patch(answer.patched);
    else if (answer.refused) {
      if ((answer.refused === 'stored_copy' || answer.refused === 'no_such_app') && tryBrowserPeerFallback(answer.refused)) return;
      // Why, for whoever looks into it: the reason is the server's word.
      page.dataset.refused = JSON.stringify(answer.refused);
      say('refused', describePageProblem('server_refusal', {
        refusal: answer.refused,
        address: config.address,
        link: config.link,
        base: entryBase(),
      }));
    }
  };

  // A row that hands a link over: the link it carries was made before the
  // press, because a browser takes a clipboard write only inside the press
  // itself, and the host's answer comes after it. A browser that refuses the
  // write shows the link beside the row, to select.
  const handOver = element => {
    const text = element.dataset.copy;
    if (!text) return;
    const fallback = element.parentElement?.querySelector('.tilo-search-handover');
    const show = () => {
      if (!fallback) return;
      fallback.hidden = false;
      const code = fallback.querySelector('code');
      if (!code) return;
      const range = document.createRange();
      range.selectNodeContents(code);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    };
    const writing = navigator.clipboard?.writeText?.(text);
    if (writing) writing.then(() => { if (fallback) fallback.hidden = true; }, show);
    else show();
  };

  // What the person does.
  page.addEventListener('click', event => {
    if (event.defaultPrevented || copies.handle(event)) return;
    // A press that sets another device up hands the tab to the site's own
    // setup screen: it needs the person's identity, which the site's page
    // holds, not this one. The screen is the entry's and shows when this
    // browser's setup asks for it (`first-screen.mjs`'s `SETUP`), so the
    // press says the person asked for it, and where the agent is set up, and
    // goes where it is served.
    const setup = event.target.closest('[data-setup]');
    if (setup && page.contains(setup)) {
      event.preventDefault();
      try {
        localStorage.setItem('tilo-setup', JSON.stringify(
          {step: 'start', at: Date.now(), asked: true, workspace: config.address.workspace}));
      } catch { /* No storage: the site's screen starts from its own state. */ }
      location.assign(setup.dataset.setup);
      return;
    }
    const element = event.target.closest('[data-a]');
    if (!element || !page.contains(element)) return;
    const action = element.dataset.a;
    if (action === 'activate') {
      // A link that names an address opens it: the browser's own step, as a link on any
      // page. A link naming the view's target (`data-t`) is an ask, as a press on a row is.
      if (element.tagName === 'A' && element.getAttribute('href') && !element.dataset.t) return;
      event.preventDefault();
      // What is typed next is not for the field the person clicked away from.
      const active = document.activeElement;
      if (editing(active) && !element.contains(active)) active.blur();
      handOver(element);
      act(element, 'activate');
    } else if (action === 'toggle' && !element.matches('input')) {
      event.preventDefault();
      act(element, 'toggle');
    } else if (action === 'value' && element.dataset.v !== undefined) {
      act(element, {value: element.dataset.v});
    } else if (action === 'browser') {
      // The person's own actions run here, in this press (`browserAction`).
      event.preventDefault();
      browserAction(element.dataset.browser);
    } else if (action === 'back') {
      event.preventDefault();
      // The column behind the one in front comes to the front, as a narrow
      // window shows it. A page with nothing behind it is a step of the
      // browser's to go back to, if this page put one there.
      const front = page.querySelector('[data-pane][data-front]');
      const behind = front && [...front.parentElement.querySelectorAll(':scope>[data-pane]')].filter(pane => pane !== front).pop();
      if (behind) { delete front.dataset.front; behind.dataset.front = ''; }
      else if (history.state?.tilo) history.back();
    }
  });
  // A drag on the canvas or on a window's frame is the shell's own gesture: the place it carries
  // moves, its edge sizes the place, or the window comes forward, through the same arranging
  // actions a device's pointer commits. The page sends a press that travelled whole — its press,
  // its moves and its release, at the points it was made in the view's own logical pixels — into
  // the view's widgets; a press that stayed is the element's own, as the page's clicks are.
  let gesture = null;
  const pointOf = event => {
    const box = page.getBoundingClientRect();
    return {x: event.clientX - box.left, y: event.clientY - box.top};
  };
  // The view's pixels are whole: the pointer reaches it rounded, as a device's does.
  const pointerAsk = (kind, at) => ({pointer: {kind, x: Math.round(at.x), y: Math.round(at.y)}});
  // Where a press reaches the shell as input rather than as an element's own action: the canvas
  // and a window's frame, and nowhere on a control they hold.
  const shellHolds = target =>
    target instanceof Element
    && target.closest('[data-w=Map],[data-w=WindowFrame]') !== null
    && target.closest('[data-a],[data-t],input,textarea,select,a,button') === null;
  page.addEventListener('pointerdown', event => {
    if (event.button !== 0 || !shellHolds(event.target)) return;
    gesture = {start: pointOf(event), id: event.pointerId, moved: false};
    // The page hears every move the gesture makes, wherever the pointer goes; a browser that
    // will not capture it still sends the moves over the page, which is where a window is.
    try { page.setPointerCapture(event.pointerId); } catch { /* no capture */ }
    event.preventDefault();
  });
  page.addEventListener('pointermove', event => {
    if (!gesture || event.pointerId !== gesture.id) return;
    const at = pointOf(event);
    if (!gesture.moved) {
      // A press that travels is a drag, and from here it is the view's: the press reaches it at
      // the point it started, where the gesture began.
      if (Math.hypot(at.x - gesture.start.x, at.y - gesture.start.y) < 4) return;
      gesture.moved = true;
      ask(pointerAsk('down', gesture.start));
    }
    event.preventDefault();
  });
  const pointerLetGo = event => {
    if (!gesture || event.pointerId !== gesture.id) return;
    const held = gesture;
    gesture = null;
    if (!held.moved) return;
    const at = pointOf(event);
    ask(pointerAsk('move', at));
    ask(pointerAsk('up', at));
    event.preventDefault();
  };
  page.addEventListener('pointerup', pointerLetGo);
  page.addEventListener('pointercancel', () => { gesture = null; });

  fieldSubmissions(page, act, () => composing);
  // A form's Enter runs what its own button runs; the browser never sends it.
  // A slider steps with its arrow keys, and an element that acts without being a button
  // presses with Enter or Space, as a native control does.
  page.addEventListener('keydown', event => {
    const element = event.target;
    if (!element?.dataset || !page.contains(element) || editing(element)) return;
    const action = element.dataset.a;
    if (action === 'slider') {
      const step = {ArrowRight: 'increment', ArrowUp: 'increment', ArrowLeft: 'decrement', ArrowDown: 'decrement'}[event.key];
      if (!step) return;
      event.preventDefault();
      act(element, step);
    } else if ((action === 'activate' || action === 'toggle') && !element.matches('button,a')
      && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault();
      act(element, action);
    }
  });
  page.addEventListener('submit', event => {
    event.preventDefault();
    const run = event.target.querySelector('button[type=submit][data-a=activate]');
    if (run) act(run, 'activate');
  });
  page.addEventListener('change', event => {
    const element = event.target;
    if (element.dataset?.a === 'toggle') act(element, 'toggle');
  });
  page.addEventListener('input', event => {
    const element = event.target;
    if (composing || event.isComposing) return;
    if (element.dataset?.a === 'value' || element.dataset?.a === 'edit') typed(element);
  });
  page.addEventListener('compositionstart', () => { composing = true; });
  page.addEventListener('compositionend', event => {
    composing = false;
    const element = event.target;
    if (element.dataset?.a === 'value' || element.dataset?.a === 'edit') typed(element);
  });
  page.addEventListener('focusin', event => {
    const element = event.target;
    if (element.dataset?.a === 'value' || element.dataset?.a === 'edit') act(element, 'focus');
  });
  // Where the caret is matters to the app (a new block goes after it): told
  // when the person moves it, not on every key they type.
  const graphemes = (text, offset) => [...new Intl.Segmenter().segment(text.slice(0, offset))].length;
  const selected = () => {
    const element = document.activeElement;
    if (composing || element?.dataset?.a !== 'value' || !element.matches('input,textarea')) return;
    const text = element.value;
    const anchor = graphemes(text, element.selectionStart ?? 0);
    const focus = graphemes(text, element.selectionEnd ?? 0);
    const said = `${numberOf(element)}:${anchor}:${focus}`;
    if (said === lastSelection) return;
    lastSelection = said;
    act(element, {select: {anchor, focus}});
  };
  page.addEventListener('mouseup', () => setTimeout(selected));
  page.addEventListener('keyup', event => {
    if (/^(Arrow|Home|End|Page)/.test(event.key)) selected();
  });

  addEventListener('popstate', () => {
    if (results?.restore()) return;
    restoring = true;
    ask({open: addressOf()});
  });

  // ---- The person's notifications ----
  // A page that is not in front shows the notices the person's devices hold as browser
  // notifications, and answers the ones its person dismisses there, so they leave every device of
  // theirs. The browser's permission is asked from a press of theirs, never on the page's own.
  const noticesShown = typeof globalThis.Notification === 'function' ? browserNotices({
    hidden: () => document.hidden,
    Notification: globalThis.Notification,
    answer: id => {
      if (link) link.send({answer_notice: {id}}).catch(() => {});
    },
    focus: () => globalThis.focus?.(),
  }) : null;
  const askToNotify = () => {
    if (!noticesShown || globalThis.Notification.permission !== 'default') return;
    globalThis.Notification.requestPermission()
      .then(() => noticesShown.visibilityChanged())
      .catch(() => {});
  };
  addEventListener('pointerdown', askToNotify, {once: true});
  addEventListener('keydown', askToNotify, {once: true});
  addEventListener('visibilitychange', () => noticesShown?.visibilityChanged());

  // ---- A browser of the person's waiting to be signed in ----
  // A tab that holds no root shows a ticket, and the person runs `tilo device add` with it on a
  // device of theirs. That device may hold no root either: it hands the signing on, and this
  // page, which holds the person's root, is where it happens. The page lists what waits for its
  // person (`identity.mjs`'s `signInsWaiting`, the host's `devices#pending` list) and asks about
  // one: the device's name and what certifying it makes it. The root signs, the host answers the
  // tab's ticket, and the tab reads its certificate when it follows it.
  let signInAsked = null;
  let personHeld = null;
  let personAbsent = false;
  const signInsAnswered = new Set();
  const signInBar = () => {
    let bar = document.getElementById('tilo-sign-in');
    if (bar) return bar;
    bar = document.createElement('div');
    bar.id = 'tilo-sign-in';
    bar.hidden = true;
    bar.setAttribute('role', 'alertdialog');
    bar.setAttribute('aria-labelledby', 'tilo-request-title');
    bar.setAttribute('aria-describedby', 'tilo-request-detail');
    bar.innerHTML = '<strong id="tilo-request-title"></strong><p id="tilo-request-detail"></p>'
      + '<button type="button" id="tilo-sign-in-deny" data-sign-in-answer="deny"></button>'
      + '<button type="button" id="tilo-sign-in-allow" data-sign-in-answer="allow"></button>';
    bar.addEventListener('click', event => {
      const answer = event.target.closest('[data-sign-in-answer]');
      if (!event.isTrusted || !answer || answer.hidden || bar.hidden) return;
      event.preventDefault();
      answerSignInShown(answer.dataset.signInAnswer === 'allow');
    });
    document.body.append(bar);
    return bar;
  };
  // One question at a time. Keep the controls tied to the question the
  // person read, even when another read finishes during their answer.
  const showSignIn = request => {
    if (signInAsked) return;
    signInAsked = request;
    const bar = signInBar();
    const agent = request.kind === 'agent';
    if (agent) bar.dataset.agent = 'waiting';
    else bar.dataset.signIn = request.label;
    bar.querySelector('strong').textContent = agent ? `Agent on ${request.computer}` : `Sign “${request.label}” in?`;
    bar.querySelector('p').textContent = agent ? request.words : `It becomes one of your devices: ${request.capability}.`;
    bar.querySelector('[data-sign-in-answer="allow"]').textContent = agent ? 'Allow once' : 'Sign in';
    bar.querySelector('[data-sign-in-answer="deny"]').textContent = agent ? 'Decline' : 'Not now';
    for (const button of bar.querySelectorAll('button')) button.hidden = false;
    bar.hidden = false;
  };
  const hideSignIn = () => {
    signInAsked = null;
    const bar = signInBar();
    bar.hidden = true;
    delete bar.dataset.signIn;
    delete bar.dataset.agent;
  };
  const answerSignInShown = async approved => {
    const request = signInAsked;
    if (!request) return;
    const bar = signInBar();
    for (const button of bar.querySelectorAll('button')) button.hidden = true;
    try {
      if (request.kind === 'agent') {
        bar.dataset.agent = 'answering';
        await (await certifiedPeer()).answerAgent(request.record, approved);
        hideSignIn();
        return;
      }
      const id = await siteModule('identity.mjs');
      const host = await id.approvalHost(peer);
      await id.answerSignIn(host, personHeld, request, approved);
      signInsAnswered.add(request.digest);
      bar.querySelector('strong').textContent = approved
        ? `“${request.label}” is signed in.` : `“${request.label}” was not signed in.`;
      bar.querySelector('p').textContent = '';
      setTimeout(hideSignIn, 4000);
    } catch (error) {
      // Never let a second press answer a stale or changed question.
      bar.querySelector('p').textContent = 'Could not confirm your answer. Checking again…';
      setTimeout(hideSignIn, 2000);
      console.warn('sign-in: answering a request', error);
    }
  };
  // Only a setup this tab started opens a session to look for a program.
  // The peer checks membership, the computer's signature and the read id.
  let checkingAgent = false;
  const lookForAgent = async device => {
    if (document.hidden || signInAsked || checkingAgent) return;
    checkingAgent = true;
    try {
      const question = await (await certifiedPeer()).pendingAgent(device);
      if (question) showSignIn({...question, kind: 'agent'});
    } catch (error) {
      // The computer may still be joining the workspace.
      if (error.name !== 'SecurityError') console.debug('agent setup:', error.message);
    } finally {
      checkingAgent = false;
    }
  };
  const lookForSignIns = async () => {
    if (!peer || signInAsked || personAbsent) return;
    try {
      const id = await siteModule('identity.mjs');
      if (!personHeld) {
        if (!(await id.keptIdentity().catch(() => null))?.rootPublicKey) { personAbsent = true; return; }
        personHeld = await id.browserIdentity({create: false}).catch(() => null);
        if (!personHeld) return;
      }
      const host = await id.approvalHost(peer);
      const waiting = await id.signInsWaiting(host, personHeld).catch(() => []);
      const next = waiting.find(request => !signInsAnswered.has(request.digest));
      if (next) showSignIn(next);
    } catch (error) {
      console.warn('sign-in: the browsers waiting', error);
    }
  };
  lookForSignIns();
  setInterval(lookForSignIns, 2000);
  const followAgent = async () => {
    const {keptMembership} = await siteModule('workspaces.mjs');
    const membership = keptMembership({host: {origin: peer ?? config.link.origin}});
    if (!membership?.userPublicKey) return;
    const {agentComputer} = await siteModule('peer.mjs');
    const watch = agentComputer(membership.userPublicKey, config.address.workspace);
    if (!watch || watch.until <= Date.now()) return;
    lookForAgent(watch.device);
    const follow = setInterval(() => {
      if (Date.now() < watch.until) lookForAgent(watch.device);
      else clearInterval(follow);
    }, 2000);
  };
  followAgent().catch(error => console.debug('agent setup:', error.message));

  const connect = async () => {
    if (!globalThis.WebTransport) {
      if (tryBrowserPeerFallback('no_webtransport')) return;
      say('refused', describePageProblem('no_webtransport', {address: config.address, link: config.link, base: entryBase()}));
      return;
    }
    if (!config.link) {
      say('refused', describePageProblem('no_link', {address: config.address, link: config.link, base: entryBase()}));
      return;
    }
    let devicesError = null;
    const found = await devices().catch(error => {
      devicesError = error;
      console.warn("tilo-page: reading browser devices failed", error);
      return [];
    });
    if (devicesError) {
      say('refused', describePageProblem('device_store_failed', {
        address: config.address,
        link: config.link,
        error: devicesError,
        base: entryBase(),
      }));
      return;
    }
    if (!found.length) {
      // If this browser IS signed in (holds a host membership) but holds no
      // pure-JS WebCrypto Ed25519 certificate yet (e.g. sealed-seed key on
      // Firefox/Safari, or a certificate not yet indexed in tilo-browser-devices),
      // never lie and tell the person they aren't signed in.
      if (hasStoredMembership()) {
        const reauthKey = `tilo-page-reauth:${config.address.workspace}`;
        let alreadyReauthed = false;
        try {
          alreadyReauthed = sessionStorage.getItem(reauthKey) === '1';
          if (!alreadyReauthed) sessionStorage.setItem(reauthKey, '1');
        } catch { /* ignore */ }
        if (!alreadyReauthed) {
          markFastServerSkip();
          location.replace(browserPeerUrl(config.address, {base: entryBase()}));
          return;
        }
        if (tryBrowserPeerFallback('no_webcrypto_device_cert')) return;
      }
      markFastServerSkip();
      say('refused', describePageProblem('not_signed_in', {
        address: config.address,
        link: config.link,
        base: entryBase(),
      }));
      return;
    }
    let lastError = null;
    let sawNotMember = false;
    let triedDevices = 0;
    for (const device of found) {
      triedDevices += 1;
      let opened;
      try {
        opened = await session(config, device);
      } catch (error) {
        lastError = error;
        console.warn('tilo-page: WebTransport session failed', error);
        continue;
      }
      if (!opened) {
        lastError = new Error('the server rejected this device certificate');
        continue;
      }
      link = opened;
      signer = device;
      ask({open: addressOf()});
      let answer;
      while ((answer = await link.next().catch(error => {
        lastError = error;
        console.warn('tilo-page: stream read failed', error);
        return null;
      }))) {
        if (answer.refused === 'not_member' && !page.querySelector('[data-p]')) {
          sawNotMember = true;
          break;
        }
        answered(answer);
      }
      link.close();
      link = null;
      signer = null;
      // The session that carried the view's steps ended: until a view on the page opened again
      // takes the call up, nothing this browser captures goes out.
      quietCall(callPeer?.voice?.call);
      unanswered = 0;
      sent.length = 0;
      redone.length = 0;
      // Nothing is out on the session that ended: a field asks its next value
      // on the one that opens in its place.
      for (const held of searching.values()) { held.out = false; held.next = null; }
      // The record no longer reaches this page: nothing of it is shown here.
      noticesShown?.follow([]);
      caughtUp();
      if (page.querySelector('[data-p]')) {
        // The session ended under an open page: open it again.
        setTimeout(connect, 1000);
        return;
      }
      if (page.dataset.refused) return;
    }
    if (!page.querySelector('[data-p]') && !page.dataset.refused) {
      if (sawNotMember) markFastServerSkip();
      say('refused', describePageProblem(sawNotMember ? 'not_member' : 'connection_failed', {
        address: config.address,
        link: config.link,
        error: lastError,
        triedDevices,
        base: entryBase(),
      }));
    }
  };
  say('opening');
  connect();
}

if (globalThis.document?.getElementById('tilo-page-config')) start();
