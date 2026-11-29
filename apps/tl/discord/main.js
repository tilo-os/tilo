// The Discord bridge: Discord's REST, gateway and voice on this side, the workspace's records,
// actions and calls on the other. It runs as the app's process, attested as this package, and it
// is the device's held connection that carries the gateway and the call lane a voice channel's
// call is bridged through.

import { startCalls } from "./src/call.js";
import { keepAvatar, linkPhoto } from "./src/avatars.js";
import { keepsRoles, rolesPlan, overwritesOf, memberRoles } from "./src/roles.js";
import { connect as connectVoice } from "./src/voice.js";
import {
  fromDiscord,
  toDiscord,
  editToDiscord,
  deleteToDiscord,
  reactToDiscord,
  threadToDiscord,
  mapping,
  webhookChannel,
  published,
  mappings,
  byThisBridge,
  chatChanges,
  changeTarget,
  messageOf,
  importOf,
  sidebarOf,
  byDiscord,
  memberToDiscord,
  placedByChange,
  personOfLink,
  linkOfUser,
  blockedToChat,
  BLOB_SCHEME,
  blocksPersona,
  CHAT,
  SELF,
} from "./src/plan.js";
import {
  API,
  ORIGIN,
  SENT_IN,
  channelsOf,
  guildChannels,
  serversOf,
  webhookSend,
  webhookEdit,
  webhookDelete,
  channelMessages,
  channelWebhooks,
  createWebhook,
  WEBHOOK_NAME,
  react,
  startThread,
  member,
  applyRole,
  setOverwrite,
  memberRole,
  registerCommands,
  answerCommand,
  whyRefused,
} from "./src/rest.js";

/// The bridge's record path: its own app's root, the accounts it bridges.
export const ACCOUNTS = `${SELF}/accounts`;

/// The app the bot's token was kept under before this app replaced it: the tag the vault item
/// the device's old keeper was adopted as carries.
export const KEPT_APP = "so.tilo.discord";

/// The id a call answered: a resource reference's id, or the id text itself.
export function referenceId(result) {
  if (!result) return null;
  if (typeof result === "string") return result;
  if (typeof result.id === "string") return result.id;
  if (typeof result.ref === "string") return result.ref;
  if (result.item && typeof result.item.id === "string") return result.item.id;
  if (typeof result.value === "string") return result.value;
  if (result.value && typeof result.value.id === "string") return result.value.id;
  return null;
}

/// A resource's published id, from the reference a call answered.
export function publishedOf(id) {
  const text = String(id ?? "");
  return text.startsWith("tl:") ? text : `tl:so.tilo.chat:${text}`;
}

/// The workspace as the bridge uses it: the SDK's one client, its calls by address, and the map
/// joining what a call made to the Discord id it is.
export function callsOf(ws) {
  return {
    ws,
    async do(call) {
      const made = await ws.do(`${call.app}#${call.action}`, call.args);
      const id = referenceId(made);
      if (call.map && id) {
        const tilo = call.app === "so.tilo.chat" ? publishedOf(id) : id;
        await ws.do(`${SELF}#map`, {
          kind: call.map.kind,
          tilo,
          discord: call.map.discord,
          origin: call.map.origin ?? "discord",
          persona: call.map.persona ?? "",
          root: call.map.root ?? "",
        });
      }
      return made;
    },
    async state(path) {
      const read = await ws.read(path);
      return read?.fields ?? read;
    },
    watch(path) {
      return ws.watch(path);
    },
    ask(question) {
      return ws.vault.ask(question);
    },
    webCall(request) {
      return ws.vault.webCall(request);
    },
    release(item) {
      return ws.vault.release(item);
    },
    /// The vault item a secret this app was moved to is kept as, by the tags it names, or `null`.
    find(tags) {
      return ws.vault.find ? ws.vault.find(tags) : null;
    },
    content(bytes) {
      return ws.files?.upload ? ws.files.upload(bytes) : null;
    },
    /// The workspace's people, each with their role.
    async members() {
      return ws.members?.list ? ws.members.list() : [];
    },
    /// This app's call lane (the SDK's `callLane`): the daemon's side of a call carried from an
    /// outside service. `null` for a workspace client that carries none, which is a bridge that
    /// reads and writes but never joins a call.
    lane() {
      const lane = ws.callLane;
      if (!lane) return null;
      return {
        carry: (pair) => lane.carry(pair),
        report: (report) => lane.report(report),
        heard: (frame) => lane.heard(frame),
        said: () => lane.said(),
        asked: () => lane.asked(),
      };
    },
  };
}

/// How long to wait before asking again for a vault item whose person is being asked whether the
/// app may read it, and how many times.
export const RELEASE_RETRY_MS = 2_000;
export const RELEASE_TRIES = 90;

/// A procedure the process runs once: the bridge starts, answers the setup its person asks for,
/// and holds the gateway of the server it bridges until the connection ends. The account record
/// is watched: the daemon starts the program as soon as the app is installed, so the server the
/// person connects, or a token item or origin that changes, opens the gateway then, not only at
/// the start.
export async function run({
  tilo,
  makeClient,
  makeVoice,
  fetch = globalThis.fetch,
  wait,
  log = () => {},
}) {
  const calls = callsOf(tilo.workspace ? tilo.workspace() : tilo);
  // The setup is answered beside whatever the bridge carries: a press reaches this process
  // through the record, and nothing else does.
  const setup = serveSetup({ calls, fetch, wait, log }).catch((error) =>
    log(`the setup stopped: ${error?.message ?? error}`),
  );
  const holding = held({ calls, makeClient, makeVoice, fetch, wait, log }).catch((error) =>
    log(`the gateway stopped: ${error?.message ?? error}`),
  );
  await Promise.all([setup, holding]);
}

/// The server a bridge's record names, as what the held connection is keyed by: the gateway is
/// reopened when any of it changes, and closed when no server is connected.
function connectionOf(account) {
  if (!account?.guild_id || !account?.token_item) return null;
  return [
    account.guild_id,
    account.token_item ?? "",
    account.only_channel ?? "",
    account.api_origin ?? "",
    account.gateway_url ?? "",
  ].join("|");
}

/// Holds the gateway of the account the record names, reopening it when what it is keyed by
/// changes and closing it when no server is connected. The watch is the record's, so a person's
/// Connect reaches this process with no window open. What the record names besides the
/// connection — a conversation or a call paired since — is read again on every change, so a
/// pairing made while the gateway holds reaches Discord at once, with no restart.
export async function held({ calls, makeClient, makeVoice, fetch = globalThis.fetch, wait, log = () => {} }) {
  let connection = null;
  let key = null;
  // The account the record last named, shared with the open connection: it reads this on each
  // change of the workspace, so nothing it carries is fixed at the gateway's open.
  const current = { account: null };
  const look = async () => {
    const accounts = await calls.state(ACCOUNTS);
    const account = accounts?.accounts?.[0] ?? accounts;
    // A record the move carried over has no token item: the token is the vault item the old
    // keeper's entry was adopted as, found by the app and purpose it was kept for.
    if (account && !account.token_item) {
      try {
        account.token_item = (await calls.find({ app: KEPT_APP, purpose: "bot-token" })) ?? "";
      } catch (error) {
        log(`the bot's token was not found in the vault: ${error?.message ?? error}`);
      }
    }
    current.account = account;
    const next = connectionOf(account);
    if (next === key) {
      await connection?.refresh?.(account);
      return;
    }
    key = next;
    if (connection) {
      await connection.close();
      connection = null;
    }
    if (!next) return;
    try {
      connection = await openGateway({ calls, current, makeClient, makeVoice, fetch, wait, log });
    } catch (error) {
      log(`the gateway did not open: ${error?.message ?? error}`);
    }
  };
  await look();
  for await (const _ of calls.watch(ACCOUNTS)) {
    await look();
  }
  if (connection) await connection.close();
}

/// Opens the gateway of `account` and carries each side's changes: the client, and how to close
/// both the connection and the watch of the workspace's messages.
export async function openGateway({
  calls,
  current,
  makeClient,
  makeVoice,
  fetch = globalThis.fetch,
  wait,
  log = () => {},
}) {
  const account = current.account;
  const token = await released(calls, account.token_item, { wait });
  const stop = { stopped: false };
  // The overwrites asked of Discord on this connection: each is asked once.
  const asked = new Set();
  // The call lane this app's connection was granted: a client that carries none leaves the
  // bridge reading and writing, never in a call.
  const lane = calls.lane();
  let client = null;
  const carried = lane
    ? startCalls({
        calls,
        lane,
        makeVoice: makeVoice ?? ((options) => connectVoice(options)),
        log,
        gateway: {
          get user() {
            return client?.user ?? null;
          },
          joinVoice: (guild, channel) => client.joinVoice(guild, channel),
          leaveVoice: (guild) => client.leaveVoice(guild),
          standing: (guild) => client?.standing?.(guild) ?? null,
        },
      })
    : null;
  if (!carried) {
    log("this build carries no call lane: the bridge reads and writes but joins no call");
  }
  client = await import("./src/gateway.js").then(({ connect }) =>
    connect({
      make: makeClient,
      token,
      url: account.gateway_url || undefined,
      onEvent: (event) => carryFromDiscord({ calls, account: current.account, event, fetch, asked, log }),
      onVoice: (event) => carried?.hear(event),
      log,
    }),
  );
  await carried?.start();
  // `/link` and `/unlink`, registered once the gateway names the bot's application. A bridge of
  // one channel adds nothing to the server.
  if (client?.application && account.guild_id && !account.only_channel) {
    calls
      .webCall(
        registerCommands(
          { tokenItem: account.token_item, origin: account.api_origin },
          client.application,
          account.guild_id,
        ),
      )
      .catch((error) => log(`the bridge's slash commands were not registered: ${error?.message ?? error}`));
  }
  const carrying = carryFromWorkspace({ calls, current, log, stop }).catch((error) =>
    log(`the workspace's changes stopped reaching Discord: ${error?.message ?? error}`),
  );
  return {
    client,
    carrying,
    /// Read again what the record names, now that it changed and the gateway stays open: a
    /// conversation or a call paired since is carried from this change on.
    async refresh(next) {
      current.account = next;
      await carried?.refresh?.(next);
    },
    async close() {
      stop.stopped = true;
      carried?.close();
      if (typeof client?.destroy === "function") await client.destroy();
    },
  };
}

/// The bot's token, released from the workspace's vault into this process: the one place a
/// secret is a value here, and it is the app's held connection the vault answers it to. The
/// person is asked once whether the app may read the item, so a refusal saying so is waited on
/// and the call is made again.
export async function released(
  calls,
  item,
  {
    wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    tries = RELEASE_TRIES,
    retryMs = RELEASE_RETRY_MS,
  } = {},
) {
  if (!item) {
    throw new Error("this bridge keeps no bot's token in the workspace's vault");
  }
  for (let left = tries; left > 0; left -= 1) {
    try {
      return await calls.release(item);
    } catch (error) {
      if (!askedFirst(error)) throw error;
      await wait(retryMs);
    }
  }
  throw new Error(
    "the person was asked whether the bridge may read the bot's token, and did not answer in time",
  );
}

/// Whether `error` says the vault is waiting for the person to allow the app to read the item,
/// which a later call answers once they did.
function askedFirst(error) {
  return String(error?.message ?? error).includes("may not read this vault item yet");
}

/// Answer the setup presses this bridge's record names, one each: what the person asked for, and
/// the id of the press that asked, so nothing is answered twice.
export async function serveSetup({ calls, fetch = globalThis.fetch, wait, log = () => {} }) {
  const answered = new Set();
  for await (const _ of calls.watch(SELF)) {
    const accounts = await calls.state(ACCOUNTS);
    const account = accounts?.accounts?.[0] ?? accounts;
    if (!account?.setup_wants || !account.setup_ask) continue;
    const press = `${account.setup_wants}:${account.setup_ask}`;
    if (answered.has(press)) continue;
    answered.add(press);
    await answerSetup({ calls, account, fetch, wait, log });
  }
}

/// What one setup press asks this process for: the token put in the person's vault, the bot's
/// servers, a server's channels, or where to sign in with Discord. Every answer goes back through
/// the app's own action, matched to the press.
export async function answerSetup({ calls, account, fetch = globalThis.fetch, wait, log = () => {} }) {
  const ask = account.setup_ask;
  const want = account.setup_wants;
  const did = (action, args) => calls.do({ app: SELF, action, args: { ask, ...args } });
  const failed = async (problem) => {
    log(`the setup did not work: ${problem}`);
    return did("setup_failed", { problem });
  };
  try {
    if (want === "token") {
      const item = await calls.ask({
        kind: "key",
        belongsTo: [ORIGIN],
        username: "Discord bot token",
        sentIn: SENT_IN,
      });
      if (!item) {
        return await failed("No token was kept, so there is nothing to bridge with.");
      }
      return await did("keep_token", { item });
    }
    // A record the move carried over names no token item: the setup reads the vault item the
    // old keeper's entry was adopted as, as the bridge's own gateway does.
    const found = account.token_item || (await calls.find({ app: KEPT_APP, purpose: "bot-token" }));
    const token = await released(calls, found, { wait });
    if (want === "find") {
      const answer = await discord(fetch, token, "/users/@me/guilds", {}, account.api_origin);
      return await did("found_servers", { servers: serversOf(answer) });
    }
    if (want === "channels") {
      if (!account.setup_server) {
        return await failed("No server was chosen, so there are no channels to read.");
      }
      const answer = await discord(fetch, token, guildChannels(account.setup_server), {}, account.api_origin);
      return await did("found_channels", { channels: channelsOf(answer) });
    }
    if (want === "sign-in") {
      if (!account.sign_in_page) {
        return await failed("This device does not offer signing in with Discord.");
      }
      return await did("start_sign_in", await signInStart(account.sign_in_page));
    }
    return await failed("This bridge does not know that step of the setup.");
  } catch (error) {
    return await failed(String(error?.message ?? error));
  }
}

/// One request to Discord as the bot whose token this process holds: its answer, whose bodies
/// only carry what a list of servers or channels needs.
async function discord(fetch, token, path, init = {}, origin = API) {
  let answer;
  try {
    answer = await fetch(`${origin || API}${path}`, {
      ...init,
      headers: {
        authorization: `Bot ${token}`,
        "user-agent": "DiscordBot (https://tilo.so, 0.1)",
        ...(init.headers ?? {}),
      },
    });
  } catch {
    throw new Error(whyRefused({ status: 0 }));
  }
  const status = Number(answer?.status ?? 0);
  if (status < 200 || status > 299) {
    throw new Error(whyRefused({ status }));
  }
  const body = await answer.text();
  return { status, body };
}

/// Where the person goes to sign in with Discord, and the digest of the state that binds what
/// comes back to them: the page's own state when it names one, else a fresh one the page is
/// given.
export async function signInStart(page) {
  const named = /[?&]state=([^&]+)/.exec(page);
  const state = named ? decodeURIComponent(named[1]) : hex(crypto.getRandomValues(new Uint8Array(16)));
  const url = named ? page : `${page}&state=${state}`;
  return { url, sha256: await sha256Hex(state) };
}

/// `bytes` as lowercase hexadecimal.
function hex(bytes) {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/// The SHA-256 digest of `text`, in lowercase hexadecimal: the state a sign-in comes back with
/// binds the person by it, and only it is kept.
export async function sha256Hex(text) {
  const bytes = new TextEncoder().encode(text);
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
}

/// The largest file the workspace keeps from Discord: larger ones stay there.
export const MAX_FILE_BYTES = 32 * 1024 * 1024;

/// What one Discord event means, done on the workspace's side. A message's files are fetched from
/// where Discord serves them and kept in the workspace first, so the relayed message carries them.
export async function carryFromDiscord({
  calls,
  account,
  event,
  fetch = globalThis.fetch,
  asked = new Set(),
  log = () => {},
}) {
  for (const call of fromDiscord(account, event)) {
    try {
      if (call.photo) {
        // A link's picture is the avatar's bytes: one that does not come over is left as it was.
        const photo = await linkPhoto(call.photo, { fetch });
        delete call.photo;
        if (!photo) continue;
        call.args = { ...call.args, photo };
      }
      if (call.avatar) {
        // Kept once and remembered: an avatar that does not come over leaves the message
        // without a picture rather than one only Discord serves.
        const blob = await keepAvatar(call.avatar.url, { fetch, content: (bytes) => calls.content(bytes) });
        if (blob) {
          await calls.do({ app: SELF, action: "remember_avatar", args: { hash: call.avatar.hash, blob } });
          call.args = { ...call.args, avatar: `${BLOB_SCHEME}${blob}` };
        }
        delete call.avatar;
      }
      const files = await keptFiles(calls, call.attachments, { fetch, log });
      if (files.length > 0) call.args = { ...call.args, attachments: files };
      delete call.attachments;
      await calls.do(call);
    } catch (error) {
      log(`a Discord event did not reach the workspace: ${error?.message ?? error}`);
    }
  }
  if (event.source === "LAYOUT_CHANGED") {
    const adopted = await adoptServer({ calls, account, layout: event.payload, log });
    await keepRoles({ calls, account: adopted, layout: event.payload, asked, log });
    // What the server said meanwhile is read once it was (re)joined, never on each change.
    if (event.payload.fresh !== false) await readBack({ calls, account: adopted, fetch, log });
  }
  if (event.source === "COMMAND" && String(event.payload.guild_id) === String(account.guild_id)) {
    await answerSlash({ calls, account, command: event.payload, log });
  }
  // A linked member whose Discord roles were changed by hand holds the one their role here
  // gives them again.
  if (event.source === "MEMBER_CHANGED" && !event.payload.banned && !event.payload.left) {
    const link = linkOfUser(account, event.payload.user_id);
    if (link && keepsRoles(account)) {
      const roles = Array.isArray(event.payload.roles) ? event.payload.roles.map(String) : [];
      await followRole({ calls, account, link, current: roles, log });
    }
  }
}

/// What each bridged text channel said that the workspace does not hold yet: the channel's newest
/// messages, oldest first, each relayed as it would have been live. The first time the bridge
/// meets a server this is the channel's history; on every later start it is what was said while
/// the bridge was away. A message already joined to one here is not relayed again.
export async function readBack({ calls, account, fetch = globalThis.fetch, log = () => {} }) {
  if (!account) return;
  const { restMessage } = await import("./src/gateway.js");
  const rest = { tokenItem: account.token_item, origin: account.api_origin };
  for (const entry of mappings(account)) {
    if (entry?.kind !== "channel") continue;
    const shown = (account.channels ?? []).find((channel) => channel.channel_id === entry.discord);
    if (shown && shown.kind !== "text") continue;
    if (account.only_channel && account.only_channel !== entry.discord) continue;
    let listed;
    try {
      const answer = await calls.webCall(channelMessages(rest, entry.discord));
      if (Number(answer?.status ?? 200) >= 300) continue;
      listed = listedOf(answer);
    } catch (error) {
      log(`a bridged channel's earlier messages did not read: ${error?.message ?? error}`);
      continue;
    }
    if (!Array.isArray(listed)) continue;
    for (const data of [...listed].reverse()) {
      if (byDiscord(account, "message", String(data?.id ?? ""))) continue;
      await carryFromDiscord({ calls, account, event: restMessage(data), fetch, log });
    }
  }
}

/// Chat's root, whose sidebar the server's layout is brought into.
const SIDEBAR = `${CHAT}/conversations`;

/// Brings what Discord's layout shows into Chat's sidebar ([`importOf`]): a pass joins or makes
/// every category and channel, and the next, reading the record those calls wrote, finishes the
/// import once nothing is left to join.
export async function adoptServer({ calls, account, layout, log = () => {} }) {
  let state = account;
  for (let pass = 0; pass < 2; pass += 1) {
    let sidebar;
    try {
      sidebar = sidebarOf(await calls.state(SIDEBAR));
    } catch (error) {
      log(`Chat's sidebar did not read, so the server's layout waits: ${error?.message ?? error}`);
      return state;
    }
    const planned = importOf(state, layout, sidebar);
    if (planned.length === 0) return state;
    // The categories this pass joined or made, by their Discord id: a channel's call names its
    // category by that id until it is made.
    const joined = new Map();
    for (const call of planned) {
      try {
        if (call.categoryFrom) {
          const category =
            joined.get(call.categoryFrom) ?? byDiscord(state, "category", call.categoryFrom)?.tilo ?? null;
          call.args = { ...call.args, category };
          delete call.categoryFrom;
        }
        const made = await calls.do(call);
        if (call.map?.kind === "category") {
          const id = referenceId(made);
          if (id) joined.set(call.map.discord, publishedOf(id));
        } else if (call.action === "map" && call.args.kind === "category") {
          joined.set(call.args.discord, call.args.tilo);
        }
      } catch (error) {
        log(`the server's layout did not all come over: ${error?.message ?? error}`);
      }
    }
    try {
      const accounts = await calls.state(ACCOUNTS);
      state = { ...(accounts?.accounts?.[0] ?? accounts ?? state), token_item: state.token_item };
    } catch {
      return state;
    }
  }
  return state;
}

/// The files of a Discord message, each fetched from `url` and kept in the workspace as the
/// content a message here names. One that does not come over is left out, and said.
export async function keptFiles(
  calls,
  attachments,
  { fetch = globalThis.fetch, log = () => {} } = {},
) {
  const files = [];
  for (const attachment of attachments ?? []) {
    const url = String(attachment?.url ?? "");
    if (url === "") continue;
    const size = Number(attachment?.size ?? 0);
    if (size > MAX_FILE_BYTES) {
      log(`a Discord file is larger than the workspace keeps (${size} bytes): it stays there`);
      continue;
    }
    try {
      const answer = await fetch(url);
      if (!answer?.ok) throw new Error(`Discord answered ${answer?.status ?? 0}`);
      const bytes = new Uint8Array(await answer.arrayBuffer());
      const content = await calls.content(bytes);
      if (!content) throw new Error("the workspace kept no bytes");
      files.push({
        file: {
          name: String(attachment?.name || "file"),
          media: String(attachment?.media ?? ""),
          size: bytes.length,
          content,
        },
      });
    } catch (error) {
      log(`a Discord file did not come over: ${error?.message ?? error}`);
    }
  }
  return files;
}

/// What the workspace says, carried to Discord: every change the holder watches, never a call
/// on another device reaching Discord.
///
/// The watch tells the workspace's generic changes: each names the record it is of and the item
/// in it that moved (`resources`, with the app, the record and the item). A change of a message
/// in a conversation the bridge carries is read from the workspace and compared with what the
/// bridge already joined: a message it does not know is new, one whose words moved is an edit,
/// one that is gone a deletion, one whose emoji changed a reaction, and one that started a
/// thread a thread. A change this app made itself is skipped, so a message the bridge relayed
/// here is never sent back. A person the workspace removes, bans or lets back is kicked, banned
/// or unbanned in the server under each Discord account linked to them.
export async function carryFromWorkspace({ calls, current, log = () => {}, stop = { stopped: false } }) {
  const known = new Map();
  for (const entry of mappings(current.account)) {
    if (entry?.kind === "message" && entry.discord && entry.tilo) {
      known.set(entry.tilo, {
        discord: entry.discord,
        said: typeof entry.said === "string" && entry.said !== "" ? entry.said : null,
        emoji: new Set(Array.isArray(entry.emoji) ? entry.emoji : []),
      });
    }
  }
  const hooks = webhooksOf(calls, log);
  for await (const event of calls.watch()) {
    if (stop.stopped) break;
    if (byThisBridge(event)) continue;
    // The record is read again for each change: what it pairs since the gateway opened is
    // carried from the change it names.
    const account = current.account;
    if (blocksPersona(event)) await purgeBlocked({ calls, account, log });
    for (const link of keepsRoles(account) ? placedByChange(account, event) : []) {
      try {
        await followRole({ calls, account, link, current: null, log });
      } catch (error) {
        log(`a member's role did not reach Discord: ${error?.message ?? error}`);
      }
    }
    for (const { action, op } of memberToDiscord(account, event)) {
      try {
        if (!(await carries(calls, action, op, log))) continue;
        await calls.webCall(
          member({ tokenItem: account.token_item, origin: account.api_origin }, account.guild_id, op),
        );
      } catch (error) {
        log(`a member's change did not reach Discord: ${error?.message ?? error}`);
      }
    }
    for (const resource of chatChanges(event)) {
      const target = changeTarget(account, resource);
      if (!target) continue;
      try {
        await carryChange({ calls, account, event, target, known, hooks, log });
      } catch (error) {
        log(`a workspace change did not reach Discord: ${error?.message ?? error}`);
      }
    }
  }
}

/// The bridge's roles kept in line with the workspace's, against the layout Discord showed: each
/// made or corrected and joined to its role here, then each bridged channel's overwrite for the
/// roles that may do less than everyone.
export async function keepRoles({ calls, account, layout, asked = new Set(), log = () => {} }) {
  if (!keepsRoles(account)) return;
  const rest = { tokenItem: account.token_item, origin: account.api_origin };
  const plan = rolesPlan(account, layout, asked);
  const made = [];
  for (const op of plan.apply) {
    try {
      if (!(await carries(calls, "apply_role", op, log))) continue;
      const id = messageIdOf(await calls.webCall(applyRole(rest, account.guild_id, op)));
      if (!id) throw new Error(`Discord made no role for ${op.name}`);
      if (op.role_id) continue;
      await calls.do({ app: SELF, action: "map", args: { kind: "role", tilo: op.tilo, discord: id, origin: "tilo" } });
      made.push({ kind: "role", tilo: op.tilo, discord: id, origin: "tilo" });
    } catch (error) {
      log(`a workspace role did not reach Discord: ${error?.message ?? error}`);
    }
  }
  // A role made now has no overwrite anywhere yet: each bridged channel gets it.
  const overwrites =
    made.length > 0
      ? overwritesOf({ ...account, map: [...mappings(account), ...made] }, layout, asked)
      : plan.overwrites;
  for (const op of overwrites) {
    try {
      if (!(await carries(calls, "set_overwrite", op, log))) continue;
      asked.add(JSON.stringify(op));
      await calls.webCall(setOverwrite(rest, op));
    } catch (error) {
      log(`a channel's permission did not reach Discord: ${error?.message ?? error}`);
    }
  }
}

/// A linked account given the bridge's role for its person's role here, and the bridge's others
/// taken off. `current` is the account's roles in Discord when an event said them.
async function followRole({ calls, account, link, current, log }) {
  const person = personOfLink(link);
  const members = await calls.members();
  const role = members.find((member) => member?.person === person)?.role ?? null;
  const op = memberRoles(account, link.discord_user, role, current);
  if (!op || !(await carries(calls, "set_member_roles", op, log))) return;
  const rest = { tokenItem: account.token_item, origin: account.api_origin };
  for (const [roles, given] of [
    [op.add, true],
    [op.remove, false],
  ]) {
    for (const id of roles) {
      await calls.webCall(memberRole(rest, account.guild_id, op.user, id, given));
    }
  }
}

/// A slash command answered, seen only by who ran it. `/unlink` unlinks their account and says
/// from whom; `/link` says where linking is done: from the workspace, signing in with Discord.
export async function answerSlash({ calls, account, command, log = () => {} }) {
  let content;
  if (command.name === "unlink") {
    const link = linkOfUser(account, command.user_id);
    if (link) {
      await calls.do({ app: SELF, action: "unlink", args: { discord_user: command.user_id } });
      const person = personOfLink(link);
      const members = await calls.members().catch(() => []);
      const name = members.find((member) => member?.person === person)?.name?.trim() || "your Tilo account";
      content = `Unlinked from ${name}. What you write here shows under your Discord name again.`;
    } else {
      content = "This Discord account isn't linked to a Tilo account, so there was nothing to unlink.";
    }
  } else if (command.name === "link") {
    content = account.sign_in_page
      ? "Link this account from Tilo: open Discord in your workspace and choose Connect. You sign in with Discord there, and what you write here then shows as you."
      : "Linking isn't set up for this server: its Tilo workspace offers no signing in with Discord.";
  } else {
    return;
  }
  const op = { op: "answer-interaction", interaction: command.interaction, content };
  if (!(await carries(calls, "answer_interaction", op, log))) return;
  await calls.webCall(
    answerCommand({ tokenItem: account.token_item, origin: account.api_origin }, command, content),
  );
}

/// A moderator blocked a Discord account: what was mirrored of it here is removed. The record is
/// read again, as the block is its newest change.
async function purgeBlocked({ calls, account, log }) {
  let state = account;
  try {
    const accounts = await calls.state(ACCOUNTS);
    const listed = accounts?.accounts ?? [];
    state = listed.find((held) => held?.guild_id === account.guild_id) ?? listed[0] ?? account;
  } catch (error) {
    log(`the bridge's record did not read, so a block waits: ${error?.message ?? error}`);
    return;
  }
  for (const call of blockedToChat(state)) {
    try {
      await calls.do(call);
    } catch (error) {
      log(`a blocked account's message stayed: ${error?.message ?? error}`);
    }
  }
}

/// What one change of a bridged conversation's message means, done on Discord's side.
async function carryChange({ calls, account, event, target, known, hooks, log }) {
  const there = known.get(target.message) ?? null;
  // The webhook the conversation's messages go through, made in Discord the first time one does.
  const webhook = await hooks.of(account, target.conversation);
  // What the change is says whether the message is gone, which needs no read: a record can still
  // read while the change that removed it arrives.
  const fields = event.what === "removed" ? null : await readMessage(calls, target);
  if (!fields) {
    if (!there) return;
    // The message is gone here: what the bridge sent there goes too.
    const hook = mapping(account, "webhook", target.conversation)?.discord ?? "";
    for (const op of deleteToDiscord(account, target.conversation, there.discord, hook)) {
      if (!(await carries(calls, "delete_there", op, log))) continue;
      await calls.webCall(
        webhookDelete(
          { webhook, tokenItem: account.token_item, origin: account.api_origin },
          op,
        ),
      );
    }
    known.delete(target.message);
    await calls.do({
      app: SELF,
      action: "unmap",
      args: { kind: "message", tilo: target.message },
    });
    return;
  }
  // Who wrote it: the actor's own words, as the bridge's record keeps the people it linked,
  // else the name the change says.
  const actor = event.actor ?? null;
  const message = messageOf(fields, {
    id: storeId(target.message),
    writer: actor?.by ? JSON.stringify(actor.by) : null,
    said: actor?.by ? "" : (actor?.name ?? ""),
    at: number(event.time_ms),
  });
  if (!there) {
    // A message written here the bridge has not sent: it goes there once.
    for (const op of toDiscord(account, target.conversation, message)) {
      if (!(await carries(calls, "send_there", op, log))) continue;
      const answer = await calls.webCall(
        webhookSend(
          { webhook, tokenItem: account.token_item, origin: account.api_origin },
          op,
        ),
      );
      const made = messageIdOf(answer);
      if (!made) continue;
      known.set(target.message, { discord: made, said: op.content, emoji: new Set() });
      await calls.do({
        app: SELF,
        action: "map",
        args: { kind: "message", tilo: target.message, discord: made, origin: "tilo" },
      });
    }
    return;
  }
  // A thread started under the message: Discord starts it there, and the two threads are joined
  // by the id Discord answers.
  const thread = message.thread ? threadTilo(target, message.thread) : null;
  if (thread && !mapping(account, "thread", thread)) {
    for (const op of threadToDiscord(
      account,
      target.conversation,
      { id: target.id },
      there.discord,
      await threadName(calls, target, thread),
      thread,
    )) {
      if (!(await carries(calls, "start_thread_there", op, log))) continue;
      const answer = await calls.webCall(
        startThread({ tokenItem: account.token_item, origin: account.api_origin }, op),
      );
      const made = messageIdOf(answer);
      if (!made) continue;
      await calls.do({
        app: SELF,
        action: "map",
        args: {
          kind: "thread",
          tilo: op.tilo,
          discord: made,
          origin: "tilo",
          root: target.conversation,
        },
      });
    }
  }
  // The words: an edit, once the bridge knows what it last said. A message it finds already
  // carried is taken as it is, so opening the bridge never rewrites anything.
  if (there.said === null) {
    there.said = message.text;
  } else if (message.text !== there.said) {
    for (const op of editToDiscord(account, target.conversation, message, there.discord)) {
      if (!(await carries(calls, "edit_there", op, log))) continue;
      await calls.webCall(
        webhookEdit(
          { webhook, tokenItem: account.token_item, origin: account.api_origin },
          op,
        ),
      );
      there.said = message.text;
    }
  }
  // The reactions: each emoji the bot has not put there yet goes on, and each one taken back
  // here comes off.
  for (const emoji of message.reactions) {
    if (there.emoji.has(emoji)) continue;
    for (const op of reactToDiscord(account, target.conversation, message, emoji, true, there.discord)) {
      if (!(await carries(calls, "react_there", op, log))) continue;
      await calls.webCall(react({ tokenItem: account.token_item, origin: account.api_origin }, op));
      there.emoji.add(emoji);
    }
  }
  for (const emoji of [...there.emoji]) {
    if (message.reactions.includes(emoji)) continue;
    for (const op of reactToDiscord(account, target.conversation, message, emoji, false, there.discord)) {
      if (!(await carries(calls, "unreact_there", op, log))) continue;
      await calls.webCall(react({ tokenItem: account.token_item, origin: account.api_origin }, op));
      there.emoji.delete(emoji);
    }
  }
}

/// The bridge's webhooks, one per bridged text channel, by the conversation whose messages go
/// through it: found among the channel's webhooks the bot made, else made there. Discord answers
/// a webhook's token only to the bot that made it, so the token is held in this process alone,
/// never written down, and read back from Discord after a restart; the record joins the
/// conversation to the webhook's id.
export function webhooksOf(calls, log = () => {}) {
  const held = new Map();
  return {
    /// The `id/token` a message of `conversation` is sent through, or `null` when the
    /// conversation reaches no text channel or Discord made no webhook.
    async of(account, conversation) {
      const place = webhookChannel(account, conversation);
      if (!place) return null;
      if (held.has(place.channel)) return held.get(place.channel);
      const rest = { tokenItem: account.token_item, origin: account.api_origin };
      let hook = (listedOf(await calls.webCall(channelWebhooks(rest, place.channel))) ?? []).find(
        (made) => made?.name === WEBHOOK_NAME && typeof made?.token === "string",
      );
      if (!hook) {
        const op = { channel: place.channel, tilo: place.tilo };
        if (!(await carries(calls, "create_webhook", op, log))) return null;
        hook = listedOf(await calls.webCall(createWebhook(rest, place.channel)));
      }
      if (typeof hook?.id !== "string" || typeof hook?.token !== "string") {
        log("Discord made no webhook for a bridged channel: its messages from here wait");
        return null;
      }
      const address = `${hook.id}/${hook.token}`;
      held.set(place.channel, address);
      if (mapping(account, "webhook", place.tilo)?.discord !== hook.id) {
        await calls.do({
          app: SELF,
          action: "map",
          args: { kind: "webhook", tilo: place.tilo, discord: hook.id, origin: "tilo" },
        });
        // What this change plans reads the record it read: the webhook is in it from now on.
        const entry = { kind: "webhook", tilo: place.tilo, discord: hook.id, origin: "tilo" };
        if (Array.isArray(account.map)) {
          account.map = [...account.map.filter((m) => !(m.kind === "webhook" && m.tilo === place.tilo)), entry];
        } else {
          account.map = { ...(account.map ?? {}), [`webhook:${place.tilo}`]: entry };
        }
      }
      return address;
    },
  };
}

/// The JSON a web call answered: its body read, or `null`.
function listedOf(answer) {
  let body = answer?.body ?? answer;
  if (typeof body === "string") {
    try {
      body = JSON.parse(body);
    } catch {
      return null;
    }
  }
  return body ?? null;
}

/// A message's record as the workspace reads it (`chat/root-…/c1/messages/m1`), or `null` for
/// a message that is gone. The item a change names may be the message's own id rather than its
/// path, so the place it is kept is tried both ways.
async function readMessage(calls, target) {
  for (const path of messagePaths(target)) {
    try {
      const read = await calls.state(path);
      // A resource that is gone reads as nothing: a message carries fields, a removal none.
      if (read !== null && typeof read === "object" && Object.keys(read).length > 0) return read;
    } catch {
      // Not where this message is kept: the next place is.
    }
  }
  return null;
}

/// Where a message may be kept, the place its change names first.
function messagePaths(target) {
  return [
    ...new Set([
      `${target.app}/${storeId(target.message)}`,
      `${target.app}/${target.record}/${target.id}`,
      `${target.app}/${target.record}/messages/${target.id}`,
    ]),
  ];
}

/// The thread's name, as the workspace reads it.
async function threadName(calls, target, thread) {
  try {
    const read = await calls.state(`${target.app}/${storeId(thread)}`);
    return typeof read?.name === "string" ? read.name : "";
  } catch {
    return "";
  }
}

/// The published id of the thread a message names: the item's own id, under the conversation's
/// record when the record keeps it relative.
function threadTilo(target, thread) {
  const id = storeId(thread);
  return published(id.startsWith(`${target.record}/`) ? id : `${target.record}/${id}`);
}

/// A published id's words in the store: `tl:so.tilo.chat:root-…/c1/messages/m1` reads as
/// `root-…/c1/messages/m1`.
function storeId(tilo) {
  const prefix = `tl:${CHAT}:`;
  const text = String(tilo ?? "");
  return text.startsWith(prefix) ? text.slice(prefix.length) : text;
}

/// `value` as a number, or 0.
function number(value) {
  const count = Number(value);
  return Number.isFinite(count) ? count : 0;
}

/// Have the bridge's own action take `op` before Discord hears of it: its guards say what the
/// bridge may do and where, so a call it refuses is never made. `true` when it was taken.
async function carries(calls, action, op, log) {
  try {
    await calls.do({ app: SELF, action, args: { op } });
    return true;
  } catch (error) {
    log(`Discord's bridge refused a call: ${error?.message ?? error}`);
    return false;
  }
}

/// The id of the message a webhook's answer made, from the vault's answer to the call.
function messageIdOf(answer) {
  if (!answer) return null;
  let body = answer.body ?? answer;
  if (typeof body === "string") {
    try {
      body = JSON.parse(body);
    } catch {
      return null;
    }
  }
  return typeof body?.id === "string" ? body.id : null;
}

/// Whether this file is the process's entry: the daemon starts the package's script with no
/// window for its connection.
if (import.meta.main) {
  const log = (line) => console.error(`discord: ${line}`);
  try {
    // The client of this computer's daemon is the process's entry alone: the tests drive `run`
    // with their own workspace, so they need nothing of the SDK's native part.
    const { Tilo } = await import("tilo-sdk");
    await run({ tilo: new Tilo(), log });
  } catch (error) {
    log(`the bridge stopped: ${error?.message ?? error}`);
    process.exitCode = 1;
  }
}
