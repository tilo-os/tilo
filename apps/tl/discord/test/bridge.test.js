// A workspace bridged to a fake Discord: a message written on Discord reaches the linked
// conversation as its author, a message written here reaches the webhook under the linked
// account's name, and an edit, a deletion and a reaction follow it there.

import { test, expect } from "bun:test";
import { until } from "./until.js";
import {
  ACCOUNTS,
  adoptServer,
  answerLinked,
  linkedReply,
  MAX_FILE_BYTES,
  carryFromDiscord,
  completeSignIns,
  expireOffer,
  EXPIRED_REPLY,
  readBack,
  run,
} from "../main.js";
import { eventLog, workspace } from "./sdk.js";

/// The person `ada`, as a record keeps an actor's id: the text of its JSON.
const ADA = JSON.stringify({ member: { person: "ada" } });

/// The bridged conversation, and the record one of its messages is kept in.
const CONVERSATION = "tl:so.tilo.chat:root-lmdoxbnn/c1";
const RECORD = "root-lmdoxbnn/c1";

/// The bridge's record as the workspace holds it: one server, its one channel and webhook, and
/// the account ada linked.
function account(overrides = {}) {
  return {
    guild_id: "123",
    server: "Server",
    bot_user: "900",
    token_item: "vault.item:discord-token",
    channels: [{ channel_id: "456", kind: "text", name: "design" }],
    map: [
      { kind: "channel", tilo: CONVERSATION, discord: "456" },
      { kind: "webhook", tilo: CONVERSATION, discord: "555" },
    ],
    links: [
      {
        discord_user: "3001",
        person: ADA,
        user_name: "ada",
        display_name: "Ada",
        avatar: "abc",
      },
    ],
    ...overrides,
  };
}

/// One change as the SDK's watch reports it: generic words, the record it is of and the item in
/// it that moved, and who made it.
function change({ record = RECORD, item, actor = { by: JSON.parse(ADA) }, time = 1000, what } = {}) {
  return {
    kind: "change",
    ...(what ? { what } : {}),
    path: "chat",
    change: `change-${item}`,
    sentence: "a message moved",
    time_ms: time,
    actor,
    resources: [{ path: "chat", app: "so.tilo.chat", record, item }],
  };
}

/// The fields a message reads as.
function messageFields({
  body = "hello",
  by = "",
  written = 0,
  attachments = [],
  reactions = {},
  thread = null,
} = {}) {
  return { body, by, written, attachments, reactions, thread };
}

/// A workspace as the bridge's process sees it: the accounts record, the messages it reads by
/// path, the calls it makes and the web requests it sends. The state is the test's; the client
/// and its operations are the SDK's own (`test/sdk.js`), so a call it does not publish fails
/// here as it does on a device. `say` tells every watch of the workspace, each branch of the
/// watch on its own: the accounts record, the setup, the workspace's changes.
function fakeWorkspace({
  accounts = [account()],
  messages = {},
  webAnswer = null,
  webhooks = [{ id: "555", name: "Tilo", token: "tok" }],
} = {}) {
  const done = [];
  const requests = [];
  // The channel's webhooks Discord lists and makes, apart from the messages sent through them.
  const hooks = [];
  const released = [];
  const secret = "MTIz.GxYz.abcdefghij0123456789AB";
  const held = typeof accounts === "function" ? accounts : () => accounts;
  const reads = new Map(Object.entries(messages));
  const state = { people: [], typing: {} };
  const presence = [];
  const events = eventLog();
  const sdk = workspace({
    read(path) {
      if (path === ACCOUNTS) return { accounts: held() };
      const fields = reads.get(path);
      if (!fields) return undefined;
      return fields;
    },
    act({ path, action, args }) {
      const address = `${path.split("/")[0]}#${action}`;
      done.push({ address, args });
      // What the app writes into its own record is read back from it, as a device's record is.
      if (address === "so.tilo.discord#map") {
        const list = held();
        if (Array.isArray(list) && list[0]) list[0].map = [...(list[0].map ?? []), args];
        // The daemon sends a change the app made to its own record back to its watches.
        events.push(ACCOUNTS, { kind: "change", resources: [] });
      }
      return { id: "made1" };
    },
    events: (path) => events.watch(path),
    list(path) {
      return path === "workspace/members" ? state.people.map((member) => ({ value: member })) : [];
    },
    putContent() {
      return "tilo.content:abc123";
    },
    async webCall(request) {
      if (/\/channels\/[^/]+\/webhooks$/.test(request.url)) {
        hooks.push(request);
        if ((request.method ?? "GET") === "GET") return { status: 200, body: JSON.stringify(webhooks) };
        return { status: 200, body: JSON.stringify({ id: "556", name: "Tilo", token: "made" }) };
      }
      requests.push(request);
      if (webAnswer) return webAnswer(request);
      return { status: 200, body: JSON.stringify({ id: "9001", channel_id: "456" }) };
    },
    release(item) {
      released.push(item);
      return secret;
    },
    find() {
      return null;
    },
    composing(id) {
      return state.typing[id] ?? [];
    },
    sayPresence(said) {
      presence.push(said);
    },
  });
  return {
    tilo: sdk.tilo,
    /// Every presence word the bridge said here.
    presence,
    /// Who presence reads composing in each resource, by its published address.
    set typing(by) {
      state.typing = by;
    },
    done,
    requests,
    hooks,
    released,
    reads,
    /// The workspace's people, as the members resource lists them.
    set people(list) {
      state.people = list;
    },
    /// A change of the whole workspace's records.
    say: (event) => events.push("", event),
    /// An event of a watched path: the accounts record, or the app's own.
    said: (path, event) => events.push(path, event),
    /// What a message reads as from now on.
    message: (path, fields) => reads.set(path, fields),
    finish() {
      events.close();
    },
  };
}

/// A fake gateway client: the bridge wires its handlers, and the test says what arrives.
function fakeGateway() {
  const handlers = new Map();
  const client = {
    on(name, handler) {
      handlers.set(name, [...(handlers.get(name) ?? []), handler]);
      return this;
    },
    /// Whether the bridge has wired `name`, so a test emits only once something listens.
    has(name) {
      return handlers.has(name);
    },
    async login() {
      return this;
    },
    emit(name, ...args) {
      for (const handler of handlers.get(name) ?? []) handler(...args);
    },
  };
  return client;
}

test("a message goes each way, and an edit, a deletion and a reaction follow", async () => {
  const gateway = fakeGateway();
  const workspace = fakeWorkspace();
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => gateway,
    // Discord's CDN is out of reach here: the author's avatar does not come over.
    fetch: async () => ({ status: 404, ok: false }),
    log: () => {},
  });

  // A message written on Discord reaches the linked conversation as its author.
  await until(() => gateway.has("messageCreate"), "the gateway");
  gateway.emit("messageCreate", {
    id: "777",
    channelId: "456",
    guildId: "123",
    content: "look at this :party:!",
    createdTimestamp: 1000,
    webhookId: null,
    author: { id: "3001", username: "ada", avatar: "abc", bot: false },
    reference: null,
  });
  await until(
    () => workspace.done.some((call) => call.address === "so.tilo.chat#relay"),
    "the relay",
  );
  const relay = workspace.done.find((call) => call.address === "so.tilo.chat#relay");
  expect(relay.args.to).toBe(CONVERSATION);
  expect(relay.args.by).toBe("ada");
  expect(relay.args.service).toBe("Discord");
  // An avatar that did not come over leaves no picture, never an address only Discord serves.
  expect(relay.args.avatar).toBe("");
  expect(
    workspace.done.some(
      (call) => call.address === "so.tilo.discord#map" && call.args.discord === "777",
    ),
  ).toBe(true);

  // A message written here reaches the webhook, and what it made is joined to the message. The
  // bridge's own action takes it first, so Discord hears only what its guards allow.
  const message = `chat/${RECORD}/messages/m1`;
  workspace.message(message, messageFields({ body: "hello" }));
  workspace.say(change({ item: "messages/m1" }));
  await until(() => workspace.requests.length >= 1, "the send");
  const carried = workspace.done.find((call) => call.address === "so.tilo.discord#send_there");
  expect(carried?.args.op).toMatchObject({ op: "send", channel: "456", content: "hello" });
  const send = workspace.requests[0];
  expect(send.url).toBe("https://discord.com/api/v10/webhooks/555/tok?wait=true");
  expect(send.method).toBe("POST");
  const sent = JSON.parse(send.body);
  // Ada linked her account: she reads as herself there, her name with her handle.
  expect(sent.username).toBe("Ada (@ada)");
  expect(sent.avatar_url).toBe("https://cdn.discordapp.com/avatars/3001/abc.png?size=128");
  expect(sent.content).toBe("hello");
  await until(
    () => workspace.done.some((call) => call.address === "so.tilo.discord#map" &&
      call.args.discord === "9001"),
    "the mapping",
  );
  const mapped = workspace.done.find(
    (call) => call.address === "so.tilo.discord#map" && call.args.discord === "9001",
  );
  expect(mapped.args.tilo).toBe(`${CONVERSATION}/messages/m1`);
  expect(mapped.args.kind).toBe("message");

  // An edit follows the message it is about.
  workspace.message(message, messageFields({ body: "hello again" }));
  workspace.say(change({ item: "messages/m1", time: 2000 }));
  await until(() => workspace.requests.length >= 2, "the edit");
  expect(
    workspace.done.some((call) => call.address === "so.tilo.discord#edit_there"),
  ).toBe(true);
  const edit = workspace.requests[1];
  expect(edit.url).toBe("https://discord.com/api/v10/webhooks/555/tok/messages/9001");
  expect(edit.method).toBe("PATCH");
  expect(JSON.parse(edit.body).content).toBe("hello again");

  // A reaction follows it too.
  workspace.message(message, messageFields({ body: "hello again", reactions: { "🎉": [ADA] } }));
  workspace.say(change({ item: "messages/m1", time: 3000 }));
  await until(() => workspace.requests.length >= 3, "the reaction");
  expect(
    workspace.done.some((call) => call.address === "so.tilo.discord#react_there"),
  ).toBe(true);
  const reacted = workspace.requests[2];
  expect(reacted.method).toBe("PUT");
  expect(reacted.url).toBe(
    `https://discord.com/api/v10/channels/456/messages/9001/reactions/${encodeURIComponent("🎉")}`,
  );

  // And a deletion, once the change says the message is gone from the workspace: no read is
  // needed for that, even while the record may still read.
  workspace.say(change({ item: "messages/m1", time: 4000, what: "removed" }));
  await until(() => workspace.requests.length >= 4, "the deletion");
  const deleted = workspace.requests[3];
  expect(deleted.method).toBe("DELETE");
  expect(deleted.url).toBe("https://discord.com/api/v10/webhooks/555/tok/messages/9001");
  expect(
    workspace.done.some(
      (call) => call.address === "so.tilo.discord#unmap" &&
        call.args.tilo === `${CONVERSATION}/messages/m1`,
    ),
  ).toBe(true);

  // The token was released to the gateway alone, never into a record or a request.
  expect(workspace.released).toEqual(["vault.item:discord-token"]);
  for (const request of workspace.requests) {
    expect(JSON.stringify(request)).not.toContain("MTIz.GxYz");
  }
  for (const call of workspace.done) {
    expect(JSON.stringify(call)).not.toContain("MTIz.GxYz");
  }

  workspace.finish();
  await running;
});

test("typing here shows in the paired channel, and typing on Discord is said here as the bridge's persona", async () => {
  const gateway = fakeGateway();
  const workspace = fakeWorkspace();
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => gateway,
    fetch: async () => ({ status: 404, ok: false }),
    log: () => {},
  });
  await until(() => gateway.has("messageCreate"), "the gateway");

  // Ada composes in the bridged conversation: Discord shows the bot typing in its channel.
  workspace.typing = { [CONVERSATION]: [JSON.parse(ADA).member] };
  await until(
    () => workspace.requests.some((request) => request.url.endsWith("/channels/456/typing")),
    "the typing notice",
  );
  const notice = workspace.requests.find((request) => request.url.endsWith("/channels/456/typing"));
  expect(notice.method).toBe("POST");

  // Ada's linked Discord account types there, and someone nobody linked: each is said here as
  // the bridge's persona, by their name on Discord, so no person here, Ada included, is ever
  // read as typing for them.
  const before = workspace.done.length;
  workspace.typing = {};
  for (const [user, name] of [
    ["3001", "Ada on Discord"],
    ["3002", "Dana"],
  ]) {
    gateway.emit("typingStart", { channelId: "456", guildId: "123", user: { id: user, name } });
  }
  await until(() => workspace.presence.length >= 2, "the typing said here");
  const key = { Resource: { app: "so.tilo.chat", id: "root-lmdoxbnn/c1", kind: "TextChannel" } };
  expect(workspace.presence).toEqual([
    {
      key,
      payload: { Composing: { composing: true } },
      persona: { service: "discord", account: "3001", name: "Ada on Discord" },
    },
    { key, payload: { Composing: { composing: true } }, persona: { service: "discord", account: "3002", name: "Dana" } },
  ]);
  expect(workspace.done.slice(before)).toEqual([]);

  // Dana sends: her typing ends here at once.
  gateway.emit("messageCreate", {
    id: "m9",
    channelId: "456",
    guildId: "123",
    content: "hi",
    author: { id: "3002", username: "dana" },
  });
  await until(() => workspace.presence.length >= 3, "the typing ended");
  expect(workspace.presence[2]).toEqual({
    key,
    payload: { Composing: { composing: false } },
    persona: { service: "discord", account: "3002", name: "Dana" },
  });

  workspace.finish();
  await running;
});

test("a generic change sends a new message once, and the bridge's own relay sends nothing back", async () => {
  const workspace = fakeWorkspace();
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => fakeGateway(),
    log: () => {},
  });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");

  // A person writes here: one change, one send.
  workspace.message(`chat/${RECORD}/messages/m1`, messageFields({ body: "hello there" }));
  workspace.say(change({ item: "messages/m1" }));
  await until(() => workspace.requests.length >= 1, "the first send");
  expect(workspace.requests).toHaveLength(1);
  expect(JSON.parse(workspace.requests[0].body).content).toBe("hello there");

  // The bridge relays a message Discord wrote into this conversation: a change of the same
  // record the app made itself. It is not carried back.
  workspace.message(`chat/${RECORD}/messages/m2`, messageFields({ body: "said on Discord", by: "Ada" }));
  workspace.say(
    change({
      item: "messages/m2",
      actor: { by: { app: "so.tilo.discord" }, app: "so.tilo.discord" },
      time: 2000,
    }),
  );

  // Another person writes here: exactly one more send, and it is theirs.
  workspace.message(`chat/${RECORD}/messages/m3`, messageFields({ body: "written here" }));
  workspace.say(change({ item: "messages/m3", time: 3000 }));
  await until(() => workspace.requests.length >= 2, "the second send");
  expect(workspace.requests).toHaveLength(2);
  expect(workspace.requests.map((request) => JSON.parse(request.body).content)).toEqual([
    "hello there",
    "written here",
  ]);
  expect(
    workspace.done.filter((call) => call.address === "so.tilo.discord#send_there"),
  ).toHaveLength(2);

  workspace.finish();
  await running;
});

test("a carried account finds the bot's token in the vault instead of asking for it", async () => {
  const found = [];
  const released = [];
  let finish;
  const finished = new Promise((resolve) => (finish = resolve));
  // A server the move carried over: its record names no token item, because the token was an
  // old keeper entry the device's vault adopted under the app and purpose it was kept for.
  const carried = { ...account(), token_item: "" };
  const sdk = workspace({
    read(path) {
      return path === ACCOUNTS ? { accounts: [carried] } : { fields: {} };
    },
    act() {
      return { id: "made1" };
    },
    events() {
      return async () => {
        await finished;
        return undefined;
      };
    },
    find(tags) {
      found.push(tags);
      return "vault.item:adopted-token";
    },
    release(item) {
      released.push(item);
      return "MTIz.GxYz.abcdefghij0123456789AB";
    },
    webCall() {
      return { status: 200, body: "{}" };
    },
  });
  const gateway = fakeGateway();
  const running = run({ tilo: sdk.tilo, makeClient: () => gateway, log: () => {} });
  await until(() => released.length > 0, "the token");
  expect(found).toEqual([{ app: "so.tilo.discord", purpose: "bot-token" }]);
  expect(released).toEqual(["vault.item:adopted-token"]);
  finish();
  await running;
});

test("a file posted on Discord is kept here and the message carries it", async () => {
  const fetched = [];
  const workspace = fakeWorkspace();
  const fetch = async (url) => {
    fetched.push(url);
    return {
      ok: true,
      status: 200,
      async arrayBuffer() {
        return new Uint8Array([1, 2, 3]).buffer;
      },
    };
  };
  const gateway = fakeGateway();
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => gateway,
    fetch,
    log: () => {},
  });
  await until(() => gateway.has("messageCreate"), "the gateway");
  gateway.emit("messageCreate", {
    id: "779",
    channelId: "456",
    guildId: "123",
    content: "look",
    createdTimestamp: 1000,
    webhookId: null,
    author: { id: "3001", username: "ada", avatar: "abc", bot: false },
    reference: null,
    attachments: [
      { url: "https://cdn.discordapp.com/attachments/456/1/shot.png", name: "shot.png", contentType: "image/png", size: 3 },
    ],
  });
  await until(
    () => workspace.done.some((call) => call.address === "so.tilo.chat#relay" && call.args.attachments?.length),
    "the relay with its file",
  );
  const relay = workspace.done.find(
    (call) => call.address === "so.tilo.chat#relay" && call.args.attachments?.length,
  );
  expect(fetched.filter((url) => url.includes("/attachments/"))).toEqual([
    "https://cdn.discordapp.com/attachments/456/1/shot.png",
  ]);
  expect(relay.args.attachments).toEqual([
    { file: { name: "shot.png", media: "image/png", size: 3, content: "tilo.content:abc123" } },
  ]);
  workspace.finish();
  await running;
});

test("a thread started here is started on Discord under the message it answers", async () => {
  const workspace = fakeWorkspace({
    accounts: [
      account({
        map: [
          { kind: "channel", tilo: CONVERSATION, discord: "456" },
          { kind: "webhook", tilo: CONVERSATION, discord: "555" },
          { kind: "message", tilo: `${CONVERSATION}/messages/m1`, discord: "9001", said: "hello" },
        ],
      }),
    ],
    messages: {
      [`chat/${RECORD}/messages/m1`]: messageFields({
        body: "hello",
        thread: { id: `${RECORD}/threads/t1` },
      }),
      [`chat/${RECORD}/threads/t1`]: { name: "topic" },
    },
    webAnswer: () => ({ status: 200, body: JSON.stringify({ id: "7001" }) }),
  });
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => fakeGateway(),
    log: () => {},
  });
  workspace.say(change({ item: "messages/m1" }));
  await until(() => workspace.requests.length > 0, "the thread");
  expect(
    workspace.done.some(
      (call) => call.address === "so.tilo.discord#start_thread_there" &&
        call.args.op.message === "9001" &&
        call.args.op.name === "topic",
    ),
  ).toBe(true);
  expect(workspace.requests[0].url).toBe(
    "https://discord.com/api/v10/channels/456/messages/9001/threads",
  );
  expect(JSON.parse(workspace.requests[0].body).name).toBe("topic");
  await until(
    () => workspace.done.some(
      (call) => call.address === "so.tilo.discord#map" &&
        call.args.kind === "thread" && call.args.discord === "7001",
    ),
    "the thread's mapping",
  );
  const mapped = workspace.done.find(
    (call) => call.address === "so.tilo.discord#map" && call.args.kind === "thread",
  );
  expect(mapped.args.tilo).toBe(`${CONVERSATION}/threads/t1`);
  expect(mapped.args.root).toBe(CONVERSATION);
  workspace.finish();
  await running;
});

test("a test's fake Discord is reached from the account's own record, both ways", async () => {
  const logins = [];
  const workspace = fakeWorkspace({
    accounts: [
      account({
        api_origin: "http://discord.test/api/v10",
        gateway_url: "ws://discord.test/gateway",
      }),
    ],
    messages: { [`chat/${RECORD}/messages/m1`]: messageFields({ body: "hello" }) },
  });
  const gateway = fakeGateway();
  gateway.login = async (token, url) => {
    logins.push(url);
    return gateway;
  };
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => gateway,
    log: () => {},
  });
  workspace.say(change({ item: "messages/m1" }));
  await until(() => logins.length > 0 && workspace.requests.length > 0, "the fake Discord");
  expect(logins).toEqual(["ws://discord.test/gateway"]);
  expect(workspace.requests[0].url.startsWith("http://discord.test/api/v10/webhooks/555")).toBe(true);
  workspace.finish();
  await running;
});

test("a server connected after the program started opens the gateway then", async () => {
  const gateways = [];
  let connected = false;
  const workspace = fakeWorkspace({
    accounts: () => [connected ? account() : { guild_id: "" }],
  });
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => {
      const gateway = fakeGateway();
      gateways.push(gateway);
      return gateway;
    },
    log: () => {},
  });

  // The daemon starts the program as the app is installed: no server is connected yet, so no
  // gateway is opened and nothing says so as a failure.
  await until(() => true, "the program started");
  expect(gateways).toHaveLength(0);
  // It idles there: the program the launcher holds stays running, with its watches open and
  // nothing ended, so a workspace with no Discord account costs it one held connection and no
  // relaunch.
  const holding = await Promise.race([
    running.then(() => "ended"),
    new Promise((resolve) => setTimeout(() => resolve("holding"), 100)),
  ]);
  expect(holding).toBe("holding");

  // The person connects the server: the record changes, and the gateway opens then.
  connected = true;
  workspace.said("so.tilo.discord/accounts", { kind: "change" });
  await until(() => gateways.length === 1, "the gateway after connecting");

  workspace.finish();
  await running;
});

test("a conversation paired after the gateway opened is carried at once", async () => {
  // The record as the workspace holds it: a server connected, and at first nothing paired.
  let pairs = [];
  let reads = 0;
  const workspace = fakeWorkspace({
    accounts: () => {
      reads += 1;
      return [account({ map: pairs })];
    },
  });
  const gateway = fakeGateway();
  const running = run({
    tilo: workspace.tilo,
    makeClient: () => gateway,
    log: () => {},
  });
  await until(() => gateway.has("messageCreate"), "the gateway");
  const opened = reads;

  // The person pairs the conversation while the gateway holds. The record is read again, so the
  // next change of that conversation reaches Discord without a restart.
  pairs = [
    { kind: "channel", tilo: CONVERSATION, discord: "456" },
    { kind: "webhook", tilo: CONVERSATION, discord: "555" },
  ];
  workspace.said("so.tilo.discord/accounts", { kind: "change" });
  await until(() => reads > opened, "the record read again");

  workspace.message(`chat/${RECORD}/messages/m1`, messageFields({ body: "hello" }));
  workspace.say(change({ item: "messages/m1" }));
  await until(() => workspace.requests.length >= 1, "the send at once");
  expect(JSON.parse(workspace.requests[0].body).content).toBe("hello");

  workspace.finish();
  await running;
});

test("a bridged channel the bot has no webhook in gets one, joined in the record", async () => {
  const workspace = fakeWorkspace({
    accounts: [account({ map: [{ kind: "channel", tilo: CONVERSATION, discord: "456" }] })],
    messages: { [`chat/${RECORD}/messages/m1`]: messageFields({ body: "hello" }) },
    webhooks: [{ id: "77", name: "Someone's", token: null }],
  });
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  workspace.say(change({ item: "messages/m1" }));
  await until(() => workspace.requests.length >= 1, "the send");
  // Discord's own list first, then the bridge's webhook made, asked of the app's own action.
  expect(workspace.hooks.map((request) => [request.method, request.url])).toEqual([
    ["GET", "https://discord.com/api/v10/channels/456/webhooks"],
    ["POST", "https://discord.com/api/v10/channels/456/webhooks"],
  ]);
  expect(JSON.parse(workspace.hooks[1].body)).toEqual({ name: "Tilo" });
  expect(
    workspace.done.some(
      (call) => call.address === "so.tilo.discord#create_webhook" &&
        call.args.op.channel === "456",
    ),
  ).toBe(true);
  // The record joins the conversation to the webhook's id; its token is kept nowhere.
  const mapped = workspace.done.find(
    (call) => call.address === "so.tilo.discord#map" && call.args.kind === "webhook",
  );
  expect(mapped.args).toEqual({ kind: "webhook", tilo: CONVERSATION, discord: "556", origin: "tilo" });
  expect(workspace.requests[0].url).toBe("https://discord.com/api/v10/webhooks/556/made?wait=true");

  // The next message goes through the same webhook, with no list or making again: the record
  // names it by then, as the daemon has sent the app's own change of it back.
  await until(
    () => workspace.done.some((call) => call.address === "so.tilo.discord#map" && call.args.kind === "webhook"),
    "the webhook's mapping",
  );
  workspace.message(`chat/${RECORD}/messages/m2`, messageFields({ body: "again" }));
  workspace.say(change({ item: "messages/m2" }));
  await until(() => workspace.requests.length >= 2, "the second send");
  expect(workspace.hooks).toHaveLength(2);
  workspace.finish();
  await running;
});

test("a server's category is made before the channels in it, which are made inside it", async () => {
  const done = [];
  let record = account({ ownership: "importing", map: [] });
  const calls = {
    async state(path) {
      if (path === "so.tilo.chat/conversations") return { channels: [] };
      return { accounts: [record] };
    },
    async do(call) {
      done.push([call.action, call.args]);
      const made = { id: `made${done.length}` };
      if (call.map) {
        record = {
          ...record,
          map: [...record.map, { kind: call.map.kind, tilo: `tl:so.tilo.chat:${made.id}`, discord: call.map.discord }],
        };
      }
      return made;
    },
  };
  await adoptServer({
    calls,
    account: record,
    layout: {
      channels: [
        { channel_id: "10", kind: "category", name: "Projects", position: 0 },
        { channel_id: "456", kind: "text", name: "design", parent: "10", position: 0 },
      ],
    },
  });
  expect(done).toEqual([
    ["new_category", { name: "Projects" }],
    ["new_channel", { name: "design", category: "tl:so.tilo.chat:made1" }],
    // The next pass reads the record those calls wrote: everything is joined, so it finishes.
    ["finish_import", { tilo_only: [] }],
  ]);
});

test("what a bridged channel said before, or while the bridge was away, is relayed once, oldest first", async () => {
  const done = [];
  const asked = [];
  const calls = {
    async webCall(request) {
      asked.push(request.url);
      // Discord answers the newest first; one of them is already joined to a message here.
      return {
        status: 200,
        body: JSON.stringify([
          { id: "803", channel_id: "456", content: "third", timestamp: "2026-11-24T09:03:00Z", author: { id: "3001", username: "ada" } },
          { id: "802", channel_id: "456", content: "second", timestamp: "2026-11-24T09:02:00Z", author: { id: "3002", username: "bob" } },
          { id: "801", channel_id: "456", content: "first", timestamp: "2026-11-24T09:01:00Z", author: { id: "3002", username: "bob" } },
        ]),
      };
    },
    async do(call) {
      done.push(call);
      return { id: `m${done.length}` };
    },
    async content() {
      return null;
    },
  };
  const held = account({
    map: [
      { kind: "channel", tilo: CONVERSATION, discord: "456" },
      { kind: "message", tilo: "tl:so.tilo.chat:m0", discord: "803" },
    ],
  });
  await readBack({ calls, account: held });
  expect(asked).toEqual(["https://discord.com/api/v10/channels/456/messages?limit=50"]);
  const relayed = done.filter((call) => call.action === "relay");
  expect(relayed.map((call) => [call.args.body, call.args.by, call.map.discord])).toEqual([
    ["first", "bob", "801"],
    ["second", "bob", "802"],
  ]);
  expect(relayed[0].args.written).toBe(Date.parse("2026-11-24T09:01:00Z"));
});

test("a person the workspace bans, lets back or removes is banned, unbanned or kicked in the server", async () => {
  const workspace = fakeWorkspace();
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");

  const people = (verb, person, sentence = "") => ({
    kind: "change",
    path: "workspace/members",
    app: "tilo.workspace",
    verb,
    what: verb === "unban" ? "edited" : "removed",
    sentence,
    time_ms: 1000,
    actor: { by: { member: { person: "mod" } } },
    resources: [{ path: "workspace/members", app: "tilo.workspace", item: `workspace/members/${person}` }],
  });
  workspace.say(people("ban", "ada", "spam"));
  workspace.say(people("unban", "ada"));
  workspace.say(people("remove-member", "ada"));
  // Someone with no Discord account linked: nothing reaches Discord for them.
  workspace.say(people("ban", "grace"));
  await until(() => workspace.requests.length >= 3, "three member calls");

  expect(workspace.requests.map((request) => [request.method, request.url.replace(/^.*\/guilds/, "")])).toEqual([
    ["PUT", "/123/bans/3001"],
    ["DELETE", "/123/bans/3001"],
    ["DELETE", "/123/members/3001"],
  ]);
  expect(workspace.requests[0].headers["x-audit-log-reason"]).toBe("spam");
  // Each passed the bridge's own action first, whose guards say who may do it there.
  expect(
    workspace.done
      .map((call) => call.address)
      .filter((address) => /#(kick|ban|unban)$/.test(address)),
  ).toEqual([
    "so.tilo.discord#ban",
    "so.tilo.discord#unban",
    "so.tilo.discord#kick",
  ]);

  workspace.finish();
  await running;
});

test("two people removed together are both kicked, one change each", async () => {
  // The feed lists a removal of several as one change per person: the bridge kicks each link.
  const workspace = fakeWorkspace({
    accounts: [
      account({
        links: [
          { discord_user: "3001", person: JSON.stringify({ member: { person: "ada" } }), user_name: "ada" },
          { discord_user: "3002", person: JSON.stringify({ member: { person: "bo" } }), user_name: "bo" },
        ],
      }),
    ],
  });
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");
  const removed = (person) => ({
    kind: "change",
    path: "workspace/members",
    verb: "remove-member",
    time_ms: 1000,
    actor: { by: { member: { person: "mod" } } },
    resources: [{ path: "workspace/members", app: "tilo.workspace", item: `workspace/members/${person}` }],
  });
  workspace.say(removed("ada"));
  workspace.say(removed("bo"));
  await until(() => workspace.requests.length >= 2, "both kicks");
  expect(workspace.requests.map((request) => [request.method, request.url.replace(/^.*\/guilds/, "")])).toEqual([
    ["DELETE", "/123/members/3001"],
    ["DELETE", "/123/members/3002"],
  ]);
  workspace.finish();
  await running;
});

test("a bridge of one channel leaves the server's members alone", async () => {
  const workspace = fakeWorkspace({ accounts: [account({ only_channel: "456" })] });
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");
  workspace.say({
    kind: "change",
    verb: "ban",
    resources: [{ path: "workspace/members", app: "tilo.workspace", item: "workspace/members/ada" }],
  });
  // A message after it is carried, so the ban was read and passed over.
  workspace.message(`chat/${RECORD}/messages/m1`, messageFields({ body: "after" }));
  workspace.say(change({ item: "messages/m1" }));
  await until(() => workspace.requests.length >= 1, "the send");
  expect(workspace.requests.map((request) => request.url).filter((url) => url.includes("/guilds/"))).toEqual([]);
  workspace.finish();
  await running;
});

test("a Discord account a moderator blocks loses what was mirrored of it here", async () => {
  const relayed = { kind: "message", tilo: "tl:so.tilo.chat:m9", discord: "779", origin: "discord", persona: "3006" };
  let held = account({ map: [...account().map, relayed] });
  const workspace = fakeWorkspace({ accounts: () => [held] });
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");

  // The moderator's block is the record's newest change: the bridge reads the record again.
  held = { ...held, blocked_personas: ["3006"] };
  workspace.say({
    kind: "change",
    verb: "block_persona",
    actor: { by: { member: { person: "mod" } } },
    resources: [{ path: "so.tilo.discord", app: "so.tilo.discord", record: "accounts", item: "x" }],
  });
  await until(() => workspace.done.some((call) => call.address === "so.tilo.chat#delete"), "the deletion");
  expect(workspace.done.filter((call) => /#(delete|unmap)$/.test(call.address))).toEqual([
    { address: "so.tilo.chat#delete", args: { m: "tl:so.tilo.chat:m9", to: null } },
    { address: "so.tilo.discord#unmap", args: { kind: "message", tilo: "tl:so.tilo.chat:m9" } },
  ]);
  workspace.finish();
  await running;
});

test("a linked member's new names and avatar are the link's, the avatar kept as their picture", async () => {
  const done = [];
  const calls = { do: async (call) => done.push([call.action, call.args]) };
  const fetched = [];
  const png = new Uint8Array([137, 80, 78, 71]);
  const fetch = async (url) => {
    fetched.push(url);
    return {
      status: 200,
      headers: new Headers({ "content-type": "image/png" }),
      arrayBuffer: async () => png.buffer,
    };
  };
  const member = (user, avatar) => ({
    source: "MEMBER_CHANGED",
    payload: { guild_id: "123", user_id: "3001", roles: [], banned: false, left: false, user, avatar },
  });
  await carryFromDiscord({
    calls,
    account: account(),
    event: member({ name: "ada_l", display_name: "Ada L." }, "def"),
    fetch,
  });
  expect(fetched).toEqual(["https://cdn.discordapp.com/avatars/3001/def.png?size=64"]);
  expect(done).toEqual([
    ["rename_link", { discord_user: "3001", user_name: "ada_l", display_name: "Ada L.", avatar: "def" }],
    ["set_link_photo", { discord_user: "3001", avatar: "def", photo: "data:image/png;base64,iVBORw==" }],
  ]);

  // Nothing new about them: nothing is written, nothing fetched.
  done.length = 0;
  fetched.length = 0;
  await carryFromDiscord({
    calls,
    account: account({
      links: [{ ...account().links[0], user_name: "ada", display_name: "Ada", avatar: "abc", photo_avatar: "abc" }],
    }),
    event: member({ name: "ada", display_name: "Ada" }, "abc"),
    fetch,
  });
  expect([done, fetched]).toEqual([[], []]);

  // An account nobody linked is no one's to follow.
  await carryFromDiscord({ calls, account: account({ links: [] }), event: member({ name: "x" }, "f"), fetch });
  expect(done).toEqual([]);
});

test("a Discord author's avatar is kept here once and the message shows the workspace's copy", async () => {
  const done = [];
  const kept = [];
  const hash = "c".repeat(64);
  const calls = {
    do: async (call) => done.push([call.action, call.args]),
    content: async (bytes) => {
      kept.push([...bytes]);
      return `tilo.content:${hash}`;
    },
  };
  const fetched = [];
  const fetch = async (url) => {
    fetched.push(url);
    return {
      status: 200,
      headers: new Headers({ "content-type": "image/png" }),
      arrayBuffer: async () => new Uint8Array([137, 80, 78, 71]).buffer,
    };
  };
  const said = (id) => ({
    source: "MESSAGE_CREATED",
    payload: {
      id,
      channel_id: "456",
      content: "hi",
      timestamp_ms: 1000,
      author: { id: "3009", name: "eve", avatar: "e1" },
    },
  });
  await carryFromDiscord({ calls, account: account(), event: said("801"), fetch });
  expect(fetched).toEqual(["https://cdn.discordapp.com/avatars/3009/e1.png?size=128"]);
  expect(kept).toEqual([[137, 80, 78, 71]]);
  expect(done.map(([action]) => action)).toEqual(["remember_avatar", "relay"]);
  expect(done[0][1]).toEqual({ hash: "e1", blob: hash });
  expect(done[1][1].avatar).toBe(`tilo-blob://${hash}`);

  // Once the record keeps it, the next message names it without asking Discord again.
  done.length = 0;
  fetched.length = 0;
  await carryFromDiscord({ calls, account: account({ avatars: { e1: hash } }), event: said("802"), fetch });
  expect(fetched).toEqual([]);
  expect(done.map(([action, args]) => [action, args.avatar])).toEqual([["relay", `tilo-blob://${hash}`]]);
});

test("a linked person given a new role here holds its bridge role in the server", async () => {
  const roles = ["viewer", "commenter", "editor", "moderator", "owner"].map((tilo, n) => ({
    kind: "role",
    tilo,
    discord: String(701 + n),
  }));
  const workspace = fakeWorkspace({ accounts: [account({ map_roles: true, map: [...account().map, ...roles] })] });
  workspace.people = [{ person: "ada", role: "moderator" }];
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");
  workspace.say({
    kind: "change",
    verb: "set-role",
    actor: { by: { member: { person: "owner" } } },
    resources: [{ path: "workspace/members", app: "tilo.workspace", item: "workspace/members/ada" }],
  });
  await until(() => workspace.requests.length >= 5, "the member's roles");
  expect(workspace.requests.map((request) => [request.method, request.url.replace(/^.*\/guilds/, "")])).toEqual([
    ["PUT", "/123/members/3001/roles/704"],
    ["DELETE", "/123/members/3001/roles/701"],
    ["DELETE", "/123/members/3001/roles/702"],
    ["DELETE", "/123/members/3001/roles/703"],
    ["DELETE", "/123/members/3001/roles/705"],
  ]);
  workspace.finish();
  await running;
});

test("a person joining by an invitation holds their bridge role in the server", async () => {
  const roles = ["viewer", "commenter", "editor", "moderator", "owner"].map((tilo, n) => ({
    kind: "role",
    tilo,
    discord: String(701 + n),
  }));
  const workspace = fakeWorkspace({ accounts: [account({ map_roles: true, map: [...account().map, ...roles] })] });
  workspace.people = [{ person: "ada", role: "editor" }];
  const running = run({ tilo: workspace.tilo, makeClient: () => fakeGateway(), log: () => {} });
  await until(() => workspace.released.length > 0 || workspace.done.length > 0, "the bridge");
  // A member's change names the person it is about, and the verb it is: ada joined, at the
  // invitation of whoever sent it, and her role here is the one her Discord account holds there.
  workspace.say({
    kind: "change",
    verb: "join",
    actor: { by: { member: { person: "ada" } } },
    resources: [{ path: "workspace/members", app: "tilo.workspace", item: "workspace/members/ada" }],
  });
  await until(() => workspace.requests.length >= 1, "the joiner's role");
  expect(workspace.requests.map((request) => [request.method, request.url.replace(/^.*\/guilds/, "")])).toEqual([
    ["PUT", "/123/members/3001/roles/703"],
    ["DELETE", "/123/members/3001/roles/701"],
    ["DELETE", "/123/members/3001/roles/702"],
    ["DELETE", "/123/members/3001/roles/704"],
    ["DELETE", "/123/members/3001/roles/705"],
  ]);
  expect(workspace.done.some((call) => call.address === "so.tilo.discord#set_member_roles")).toBe(true);
  workspace.finish();
  await running;
});

test("/unlink unlinks the account and says from whom; /link offers a one-time link that runs out", async () => {
  const done = [];
  const requests = [];
  const fetches = [];
  const calls = {
    do: async (call) => done.push([call.action, call.args]),
    webCall: async (request) => requests.push(request),
    members: async () => [{ person: "ada", name: "Ada Lovelace", role: "editor" }],
    link: async () => "https://app.tilo.so/so.tilo.discord/accounts/1",
  };
  const fetch = async (url, init) => {
    fetches.push({ url, method: init?.method, body: init?.body });
    return { ok: true, status: 200 };
  };
  const command = (name, user = "3001") => ({
    source: "COMMAND",
    payload: {
      interaction: "77",
      token: "itok",
      application: "950",
      guild_id: "123",
      name,
      user_id: user,
      user_name: "ada",
    },
  });
  const answered = () => JSON.parse(requests.at(-1).body);
  const replied = () => JSON.parse(fetches.at(-1).body);

  await carryFromDiscord({ calls, account: account(), event: command("unlink"), fetch });
  expect(done.slice(0, 2)).toEqual([
    ["unlink", { discord_user: "3001" }],
    ["answer_interaction", { op: { op: "answer-interaction", interaction: "77", content: answered().data.content } }],
  ]);
  expect(requests.at(-1).url).toBe("https://discord.com/api/v10/interactions/77/itok/callback");
  expect(answered()).toEqual({
    type: 4,
    data: { flags: 64, content: "Unlinked from Ada Lovelace. What you write here shows under your Discord name again." },
  });

  await carryFromDiscord({ calls, account: account(), event: command("unlink", "4004"), fetch });
  expect(answered().data.content).toContain("isn't linked to a Tilo account");

  // `/link` keeps a one-time check and offers the account a button to the workspace's link,
  // seen only by who ran it: ten minutes later, an offer nobody took says so in an edit.
  await carryFromDiscord({ calls, account: account(), event: command("link", "4004"), fetch });
  const offer = done.find(([action]) => action === "offer_link")?.[1];
  expect(offer).toMatchObject({
    discord_user: "4004",
    user_name: "ada",
    interaction: "77",
  });
  expect(offer.check).toMatch(/^[0-9a-f]{64}$/);
  expect(fetches.at(-1).url).toBe("https://discord.com/api/v10/interactions/77/itok/callback");
  const reply = replied();
  expect(reply.data.flags).toBe(64);
  expect(reply.data.components[0].components[0]).toMatchObject({
    type: 2,
    style: 5,
    label: "Link in Tilo",
  });
  expect(reply.data.components[0].components[0].url).toMatch(
    /^https:\/\/app\.tilo\.so\/so\.tilo\.discord\/accounts\/1#\?link=[0-9a-f]{64}$/,
  );
  // The reply carries no secret but the one it must: the token itself.
  expect(offer.check).not.toBe(reply.data.components[0].components[0].url.split("link=")[1]);

  // An offer still standing is edited to say it ran out; one someone took is left to the
  // link's own reply.
  const standing = {
    ...calls,
    state: async () => ({ accounts: [{ ...account(), link_offers: [{ check: offer.check }] }] }),
  };
  const before = fetches.length;
  expect(await expireOffer({ calls: standing, account: account(), command: command("link").payload, check: offer.check, fetch })).toBe(true);
  expect(fetches).toHaveLength(before + 1);
  expect(fetches.at(-1).url).toBe("https://discord.com/api/v10/webhooks/950/itok/messages/@original");
  expect(replied().content).toBe(EXPIRED_REPLY);
  expect(done.at(-1)).toEqual([
    "answer_interaction",
    { op: { op: "answer-interaction", interaction: "77", content: EXPIRED_REPLY } },
  ]);
  const taken = { ...calls, state: async () => ({ accounts: [{ ...account(), link_offers: [] }] }) };
  expect(await expireOffer({ calls: taken, account: account(), command: command("link").payload, check: offer.check, fetch })).toBe(false);
  expect(fetches).toHaveLength(before + 1);

  // A workspace that offers no link says where linking is done rather than a dead button.
  const unlinked = { ...calls, link: async () => null };
  await carryFromDiscord({ calls: unlinked, account: account(), event: command("link", "4004"), fetch });
  expect(replied().data.components).toBeUndefined();
  expect(replied().data.content).toContain("Linking isn't set up");

  // A command of another server is not this bridge's to answer.
  const was = requests.length;
  await carryFromDiscord({
    calls,
    account: account(),
    event: { ...command("unlink"), payload: { ...command("unlink").payload, guild_id: "999" } },
    fetch,
  });
  expect(requests).toHaveLength(was);
});

test("a sign-in the workspace finished is released its grant and linked to its person", async () => {
  const done = [];
  const released = [];
  const asked = [];
  const calls = {
    do: async (call) => done.push(call),
    async state(path) {
      if (path === "so.tilo.discord/accounts") {
        return {
          accounts: [
            account({
              sign_ins: [
                { sign_in: "s1", person: "ada", state: "finished" },
                { sign_in: "s2", person: "bo", state: "offered", page: "https://discord.test" },
              ],
            }),
          ],
        };
      }
      return {};
    },
    async find(tags) {
      asked.push(tags);
      return "vault.item:sign-in";
    },
    async release(item) {
      released.push(item);
      return "the-grant";
    },
  };
  const fetch = async (url, init) => {
    expect(url).toBe("https://discord.com/api/v10/users/@me");
    expect(init.headers.authorization).toBe("Bearer the-grant");
    return {
      ok: true,
      status: 200,
      async text() {
        return JSON.stringify({ id: "3001", username: "ada_discord", global_name: "Ada", avatar: "abc" });
      },
    };
  };
  await completeSignIns({ calls, account: account(), fetch, log: () => {} });
  expect(asked).toEqual([{ app: "so.tilo.discord", purpose: "sign-in" }]);
  expect(released).toEqual(["vault.item:sign-in"]);
  // Only the finished one is linked, to the person the sign-in was for.
  expect(done).toEqual([
    {
      app: "so.tilo.discord",
      action: "complete_sign_in",
      args: {
        sign_in: "s1",
        discord_user: "3001",
        user_name: "ada_discord",
        display_name: "Ada",
        avatar: "abc",
      },
    },
  ]);

  // A grant that is not in the vault is said and left: nothing is linked without it.
  const without = { ...calls, do: async () => {} };
  const missing = {
    ...without,
    find: async () => null,
  };
  done.length = 0;
  await completeSignIns({ calls: missing, account: account(), fetch, log: () => {} });
  expect(done).toEqual([]);
});

test("a Discord file larger than the workspace keeps is linked in the message, the rest kept", async () => {
  const done = [];
  const fetched = [];
  const calls = {
    do: async (call) => done.push(call),
    content: async () => "tilo.content:abc123",
  };
  const fetch = async (url) => {
    fetched.push(url);
    return { ok: true, status: 200, arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer };
  };
  await carryFromDiscord({
    calls,
    account: account(),
    fetch,
    event: {
      source: "MESSAGE_CREATED",
      payload: {
        id: "880",
        channel_id: "456",
        content: "look",
        author: { id: "3007", name: "bo" },
        attachments: [
          { url: "https://cdn.discordapp.com/a/cat.png", name: "cat.png", media: "image/png", size: 3 },
          { url: "https://cdn.discordapp.com/a/huge.zip", name: "huge.zip", size: MAX_FILE_BYTES + 1 },
        ],
      },
    },
  });
  const relay = done.find((call) => call.action === "relay");
  expect(relay.args.body).toBe("look\n📎 huge.zip https://cdn.discordapp.com/a/huge.zip");
  expect(relay.args.attachments.map(({ file }) => file.name)).toEqual(["cat.png"]);
  expect(fetched).toEqual(["https://cdn.discordapp.com/a/cat.png"]);
});

test("a /link someone took in the workspace edits its reply to the name they have here", async () => {
  const done = [];
  const fetches = [];
  const calls = {
    do: async (call) => done.push([call.action, call.args]),
    webCall: async () => ({ status: 200 }),
    members: async () => [{ actor: { member: { person: "ada" } }, name: "Ada Lovelace" }],
    link: async () => "https://app.tilo.so/so.tilo.discord/accounts/1",
  };
  const fetch = async (url, init) => {
    fetches.push({ url, method: init?.method, body: init?.body });
    return { ok: true, status: 200 };
  };
  await carryFromDiscord({
    calls,
    account: account({ links: [] }),
    fetch,
    event: {
      source: "COMMAND",
      payload: { interaction: "91", token: "itok91", application: "950", guild_id: "123", name: "link", user_id: "4004", user_name: "ada" },
    },
  });
  // Nothing is edited before the person takes the offer.
  const offered = fetches.length;
  await answerLinked({ calls, account: account({ links: [] }), fetch });
  expect(fetches.length).toBe(offered);

  const taken = account({
    links: [{ discord_user: "4004", person: ADA, user_name: "ada", interaction: "91" }],
  });
  await answerLinked({ calls, account: taken, fetch });
  const edit = fetches.at(-1);
  expect(edit.url).toBe("https://discord.com/api/v10/webhooks/950/itok91/messages/@original");
  expect(edit.method).toBe("PATCH");
  expect(JSON.parse(edit.body).content).toBe(linkedReply("Ada Lovelace"));
  expect(linkedReply("Ada Lovelace").startsWith("Linked to Ada Lovelace.")).toBe(true);
  expect(done.at(-1)).toEqual([
    "answer_interaction",
    { op: { op: "answer-interaction", interaction: "91", content: linkedReply("Ada Lovelace") } },
  ]);
  // Said once: a later change of the record edits nothing again.
  await answerLinked({ calls, account: taken, fetch });
  expect(fetches.length).toBe(offered + 1);
});
