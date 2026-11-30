// The workspace's own channels and emoji, carried to Discord: a channel or category made,
// renamed, moved or deleted here is made, renamed, moved or deleted there, the server lists
// them in the workspace's order, and the workspace's emoji are uploaded and settled with the
// ids Discord gives them. Each test drives a workspace change or the server's layout and reads
// the calls and web requests the bridge made.

import { test, expect } from "bun:test";
import { until } from "./until.js";
import { ACCOUNTS, callsOf, carryFromDiscord, expireOffer, reconcile, run } from "../main.js";
import { eventLog, workspace } from "./sdk.js";
import { chatMoves, discordChannelName, emojiPlan, layoutPlan, movedInDiscord, orderPlan } from "../src/layout.js";
import { sidebarOf } from "../src/plan.js";

const CAT = "tl:so.tilo.chat:c0";
const CH = "tl:so.tilo.chat:c1";
const EMOJI_RECORD = "so.tilo.chat/derived:tilo.workspace.emoji@tab:0000000000000000";
const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).toString("base64");

/// The workspace's conversations: one category holding one text channel, unless the test says
/// otherwise.
function chat({ categories = [["c0", "Design", [["c1", "general", ""]]]], top = [], archived = [] } = {}) {
  const channels = [];
  for (const [id, name, children] of categories) {
    channels.push({
      id,
      value: {
        id,
        kind: "tl.so.tilo.chat.Category",
        name,
        channels: (children ?? []).map(([cid, cname, topic]) => ({
          id: cid,
          value: { id: cid, kind: "tl.so.tilo.chat.TextChannel", name: cname, topic: topic ?? "" },
        })),
      },
    });
  }
  for (const [id, name, voice] of top) {
    channels.push({
      id,
      value: { id, kind: voice ? "tl.so.tilo.chat.VoiceChannel" : "tl.so.tilo.chat.TextChannel", name },
    });
  }
  for (const [id, name] of archived) {
    channels.push({
      id,
      value: { id, kind: "tl.so.tilo.chat.TextChannel", name, archived: true },
    });
  }
  return { channels };
}

/// The workspace's conversations as its own root reads them back: published ids, kinds, topics.
const snapshot = (options) => sidebarOf(chat(options));

/// An adopted server whose record is in line with the workspace: one category and one text
/// channel, bridged, with what Discord showed of them.
function settled(over = {}) {
  return {
    guild_id: "123",
    server: "Server",
    bot_user: "900",
    token_item: "vault.item:tok",
    api_origin: "http://discord.test/api/v10",
    ownership: "adopted",
    mirror_channels: true,
    map_roles: false,
    channels: [
      { channel_id: "d0", kind: "category", name: "Design", position: 0, parent: null, topic: "" },
      { channel_id: "d1", kind: "text", name: "general", position: 0, parent: "d0", topic: "" },
    ],
    roles: [],
    emojis: [],
    map: [
      { kind: "category", tilo: CAT, discord: "d0", origin: "tilo" },
      { kind: "channel", tilo: CH, discord: "d1", origin: "tilo" },
    ],
    links: [],
    blocked_personas: [],
    tilo_only: [],
    vanished: [],
    ...over,
  };
}

/// A workspace as the bridge's process sees it, with the resources a test stages. The state is
/// the test's; the client and its operations are the SDK's own (`test/sdk.js`).
function fake({ account = settled(), resources = { "so.tilo.chat/conversations": chat() }, web = null } = {}) {
  const done = [];
  const requests = [];
  const reads = new Map(Object.entries(resources));
  const events = eventLog();
  let current = account;
  const sdk = workspace({
    read(path) {
      if (path === ACCOUNTS) return { accounts: [current] };
      const found = reads.get(path);
      if (!found) return undefined;
      return found;
    },
    act({ path, action, args }) {
      const address = `${path.split("/")[0]}#${action}`;
      done.push({ address, args });
      if (address === "so.tilo.discord#map") {
        current = { ...current, map: [...(current.map ?? []), args] };
        return {};
      }
      return { id: `made${done.filter((call) => call.address === address).length}` };
    },
    events: (path) => events.watch(path),
    putContent() {
      return "tilo.content:abc";
    },
    release() {
      return "MTIz.GxYz.abcdef";
    },
    webCall(request) {
      requests.push(request);
      if (web) return web(request);
      return { status: 200, body: JSON.stringify({ id: "d9" }) };
    },
  });
  return {
    tilo: sdk.tilo,
    done,
    requests,
    reads,
    setAccount(next) {
      current = next;
    },
    say: (event) => events.push("", event),
    finish() {
      events.close();
    },
  };
}

function gateway() {
  const handlers = new Map();
  const client = {
    on(name, handler) {
      handlers.set(name, [...(handlers.get(name) ?? []), handler]);
      return this;
    },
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

async function bridge(options = {}) {
  const workspace = fake(options);
  const client = gateway();
  const running = run({ tilo: workspace.tilo, makeClient: () => client, fetch: options.fetch, log: () => {} });
  await until(() => client.has("messageCreate"), "the gateway");
  return { workspace, client, running };
}

/// A change of the workspace's conversations, as Chat's watch reports it.
const layout = (item = "conversations", record = "conversations") => ({
  kind: "change",
  path: "chat",
  change: `change-${item}`,
  sentence: "a channel moved",
  time_ms: 1000,
  actor: { by: { member: { person: "ada" } } },
  resources: [{ path: "chat", app: "so.tilo.chat", record, item }],
});

const called = (workspace, action) =>
  workspace.done.filter((call) => call.address === `so.tilo.discord#${action}`).map((call) => call.args);

test("a channel and a category made here are made in Discord and joined to them", async () => {
  const { workspace, running } = await bridge();
  workspace.reads.set(
    "so.tilo.chat/conversations",
    chat({
      categories: [
        ["c0", "Design", [["c1", "general", ""]]],
        ["c7", "Projects", [["c8", "roadmap", "What ships when"]]],
      ],
    }),
  );
  workspace.say(layout());
  await until(() => called(workspace, "apply_channel").length >= 2, "the new category and channel");

  const made = called(workspace, "apply_channel").map((call) => call.op);
  // The category first, then the channel inside it on the next pass, from the record the first
  // pass wrote.
  expect(made).toEqual([
    {
      op: "apply-channel",
      channel_id: null,
      tilo: "tl:so.tilo.chat:c7",
      kind: "category",
      name: "Projects",
      topic: "",
      parent: null,
      position: 1,
    },
    {
      op: "apply-channel",
      channel_id: null,
      tilo: "tl:so.tilo.chat:c8",
      kind: "text",
      name: "roadmap",
      topic: "What ships when",
      parent: "d9",
      position: 0,
    },
  ]);
  // Each is made through the bridge's own action, whose guards say who may do it there, and
  // then joined to the Discord channel Discord answered.
  expect(workspace.requests.map((request) => request.method)).toEqual(["POST", "POST"]);
  const mapped = workspace.done
    .filter((call) => call.address === "so.tilo.discord#map")
    .map((call) => call.args);
  expect(mapped).toEqual([
    { kind: "category", tilo: "tl:so.tilo.chat:c7", discord: "d9", origin: "tilo" },
    { kind: "channel", tilo: "tl:so.tilo.chat:c8", discord: "d9", origin: "tilo" },
  ]);
  workspace.finish();
  await running;
});

test("a bridged channel renamed here is renamed there, and one paired with a gone channel and category keeps them", async () => {
  const plan = layoutPlan(
    settled({
      map: [
        { kind: "category", tilo: CAT, discord: "d0", origin: "tilo" },
        { kind: "channel", tilo: CH, discord: "d1", origin: "tilo" },
        { kind: "channel", tilo: "tl:so.tilo.chat:c9", discord: "d9", origin: "tilo" },
      ],
      vanished: ["d9"],
    }),
    snapshot({ categories: [["c0", "Design", [["c1", "general renamed", ""]]]] }),
  );
  expect(plan.apply.map((item) => item.op)).toEqual([
    { op: "apply-channel", channel_id: "d1", tilo: CH, kind: "text", name: "general-renamed", topic: "", parent: "d0", position: 0 },
  ]);
  // What Discord no longer shows is let go of, never deleted again.
  expect(plan.unmap).toEqual([{ kind: "channel", tilo: "tl:so.tilo.chat:c9", keep_apart: true }]);
  expect(plan.delete).toEqual([]);
});

test("a channel deleted here is deleted there, and a channel deleted there is let go of", async () => {
  const gone = layoutPlan(
    settled({
      channels: [
        { channel_id: "d0", kind: "category", name: "Design", position: 0, parent: null },
        { channel_id: "d9", kind: "text", name: "gone", position: 1, parent: "d0" },
      ],
      map: [
        { kind: "category", tilo: CAT, discord: "d0", origin: "tilo" },
        { kind: "channel", tilo: "tl:so.tilo.chat:c9", discord: "d9", origin: "tilo" },
      ],
    }),
    snapshot(),
  );
  expect(gone.delete).toEqual([{ op: { op: "delete-channel", channel: "d9" } }]);
  expect(gone.unmap).toEqual([{ kind: "channel", tilo: "tl:so.tilo.chat:c9", keep_apart: true }]);

  // A bridge of one channel only ever follows its own.
  const one = layoutPlan(settled({ only_channel: "d1" }), snapshot());
  expect(one).toEqual({ apply: [], delete: [], unmap: [] });
});

test("the order plan puts Discord's own channels where they were and the bridged ones where the workspace lists them", () => {
  const state = settled({
    channels: [
      { channel_id: "d0", kind: "category", name: "Design", position: 0, parent: null },
      { channel_id: "d1", kind: "text", name: "general", position: 0, parent: "d0" },
      { channel_id: "d2", kind: "text", name: "random", position: 1, parent: "d0" },
    ],
    map: [
      { kind: "category", tilo: CAT, discord: "d0", origin: "tilo" },
      { kind: "channel", tilo: CH, discord: "d1", origin: "tilo" },
      { kind: "channel", tilo: "tl:so.tilo.chat:c2", discord: "d2", origin: "tilo" },
    ],
  });
  // The workspace lists `after` first: the two bridged channels swap, while the bridged pair
  // takes the two places Discord gives them.
  const swapped = snapshot({ categories: [["c0", "Design", [["c2", "after", ""], ["c1", "general", ""]]]] });
  const order = orderPlan(state, swapped);
  expect(order.categories).toEqual([]);
  expect(order.channels).toEqual([
    { channel: "d2", parent: "d0", position: 0 },
    { channel: "d1", parent: "d0", position: 1 },
  ]);
  // Already in order: nothing to say.
  expect(orderPlan(state, snapshot({ categories: [["c0", "Design", [["c1", "general", ""], ["c2", "after", ""]]]] }))).toBeNull();
  // A bridge of one channel never reorders the server.
  expect(orderPlan({ ...state, only_channel: "d1" }, swapped)).toBeNull();
});

test("the workspace's emoji are uploaded, renamed and deleted to match, and settled with their ids", async () => {
  const { workspace, running } = await bridge({
    account: settled({
      map: [...settled().map, { kind: "emoji", tilo: "old", discord: "e1", picture: "tilo.content:old" }],
      emojis: [{ emoji_id: "e1", name: "old" }],
    }),
    web: (request) => {
      if (request.url.endsWith("/guilds/123/emojis") && request.method === "POST") {
        return { status: 200, body: JSON.stringify({ id: "e9", name: "party" }) };
      }
      return { status: 200, body: JSON.stringify({}) };
    },
  });
  workspace.reads.set(EMOJI_RECORD, {
    emoji: { party: { image: PNG } },
  });
  workspace.say({
    kind: "change",
    path: "chat",
    resources: [{ path: "chat", app: "so.tilo.chat", record: "derived:tilo.workspace.emoji", item: "emoji" }],
  });
  await until(() => workspace.done.some((call) => call.address === "so.tilo.discord#settle_emoji"), "the settle");

  // The emoji nobody wants is deleted first, so a picture replaced under a name frees its slot.
  expect(workspace.requests.map((request) => [request.method, request.url.replace("http://discord.test/api/v10", "")])).toEqual([
    ["DELETE", "/guilds/123/emojis/e1"],
    ["POST", "/guilds/123/emojis"],
  ]);
  expect(JSON.parse(workspace.requests[1].body)).toMatchObject({ name: "party", roles: [] });
  expect(JSON.parse(workspace.requests[1].body).image).toBe(`data:image/png;base64,${PNG}`);
  const settledCalls = called(workspace, "settle_emoji");
  expect(settledCalls).toEqual([
    { tilo: "old", deleted: true },
    { tilo: "party", emoji_id: "e9", picture: "tilo.content:abc", was: "" },
  ]);
  workspace.finish();
  await running;
});

test("an emoji the workspace renamed is renamed in Discord rather than uploaded twice", () => {
  const state = settled({
    map: [...settled().map, { kind: "emoji", tilo: "party", discord: "e9", picture: "tilo.content:p" }],
    emojis: [{ emoji_id: "e9", name: "party" }],
  });
  const wanted = [{ name: "celebrate", picture: "tilo.content:p", image: PNG }];
  expect(emojiPlan(state, wanted)).toEqual({
    deletes: [],
    applies: [
      {
        was: "party",
        picture: "tilo.content:p",
        image: PNG,
        op: { op: "apply-emoji", emoji_id: "e9", name: "celebrate", picture: "tilo.content:p", tilo: "celebrate" },
      },
    ],
  });
  // The server's own emoji of a name the workspace wants stands for it.
  const theirs = settled({ emojis: [{ emoji_id: "own", name: "celebrate" }], map: [] });
  expect(emojiPlan(theirs, wanted)).toEqual({ deletes: [], applies: [] });
});

test("a Discord channel name is what Discord takes: text slugged, categories and voice trimmed", () => {
  expect(discordChannelName("text", "Design notes")).toBe("design-notes");
  expect(discordChannelName("text", "Grüße & Café")).toBe("gre-caf");
  expect(discordChannelName("category", "  The Lounge  ")).toBe("The Lounge");
  expect(discordChannelName("voice", "General")).toBe("General");
  expect(discordChannelName("text", ")))")).toBe("channel");
  expect(discordChannelName("text", "a".repeat(200))).toHaveLength(100);
});

test("a server's layout that came in carries what the workspace made while it was away", async () => {
  // The layout event adopts nothing here: the record is already adopted and in line, so the
  // reconcile that follows the event is what makes the workspace's newer channel.
  const workspace = fake();
  workspace.reads.set(
    "so.tilo.chat/conversations",
    chat({ categories: [["c0", "Design", [["c1", "general", ""]]], ["c7", "Projects", []]] }),
  );
  await carryFromDiscord({
    calls: callsOfFake(workspace),
    account: settled(),
    event: { source: "LAYOUT_CHANGED", payload: { channels: [] } },
    fetch: async () => ({}),
  });
  expect(called(workspace, "apply_channel").map((call) => call.op.tilo)).toEqual(["tl:so.tilo.chat:c7"]);
});

/// The bridge's calls over the workspace, for a test that drives one change alone: the app's own
/// adapter, which is what a device runs.
function callsOfFake(workspace) {
  return callsOf(workspace.tilo.workspace());
}

/// An adopted server of two categories, each with bridged text channels, and a voice channel at
/// the top level, as Discord and the workspace both list them.
function twoCategories(over = {}) {
  return settled({
    channels: [
      { channel_id: "d0", kind: "category", name: "Design", position: 0, parent: "" },
      { channel_id: "d5", kind: "category", name: "Projects", position: 1, parent: "" },
      { channel_id: "d1", kind: "text", name: "general", position: 0, parent: "d0" },
      { channel_id: "d2", kind: "text", name: "random", position: 1, parent: "d0" },
      { channel_id: "d6", kind: "text", name: "roadmap", position: 0, parent: "d5" },
      { channel_id: "d7", kind: "voice", name: "Lounge", position: 0, parent: "" },
    ],
    map: [
      { kind: "category", tilo: CAT, discord: "d0", origin: "tilo" },
      { kind: "category", tilo: "tl:so.tilo.chat:c5", discord: "d5", origin: "tilo" },
      { kind: "channel", tilo: CH, discord: "d1", origin: "tilo" },
      { kind: "channel", tilo: "tl:so.tilo.chat:c2", discord: "d2", origin: "tilo" },
      { kind: "channel", tilo: "tl:so.tilo.chat:c6", discord: "d6", origin: "tilo" },
      { kind: "channel", tilo: "tl:so.tilo.chat:c7", discord: "d7", origin: "tilo" },
    ],
    ...over,
  });
}

const inLine = () =>
  chat({
    categories: [
      ["c0", "Design", [["c1", "general", ""], ["c2", "random", ""]]],
      ["c5", "Projects", [["c6", "roadmap", ""]]],
    ],
    top: [["c7", "Lounge", true]],
  });

/// `state` with Discord's places for some of its channels changed.
function movedThere(state, places) {
  return {
    ...state,
    channels: state.channels.map((channel) => ({ ...channel, ...(places[channel.channel_id] ?? {}) })),
  };
}

test("Chat follows a channel or category moved in Discord, and is left alone when it lists them so", () => {
  const before = twoCategories();
  const workspace = sidebarOf(inLine());
  expect(chatMoves(before, workspace)).toEqual([]);
  expect(movedInDiscord(before, before, workspace)).toBe(false);

  // `random` dragged above `general`, and `Projects` above `Design`.
  const after = movedThere(before, { d2: { position: 0 }, d1: { position: 1 }, d5: { position: 0 }, d0: { position: 1 } });
  expect(movedInDiscord(before, after, workspace)).toBe(true);
  expect(chatMoves(after, workspace).map((call) => [call.action, call.args])).toEqual([
    ["move_category", { c: "tl:so.tilo.chat:c5", at: 0 }],
    ["move_category", { c: CAT, at: 1 }],
    ["move_channel", { ch: "tl:so.tilo.chat:c7", category: null, at: 0 }],
    ["move_channel", { ch: "tl:so.tilo.chat:c6", category: "tl:so.tilo.chat:c5", at: 0 }],
    ["move_channel", { ch: "tl:so.tilo.chat:c2", category: CAT, at: 0 }],
    ["move_channel", { ch: CH, category: CAT, at: 1 }],
  ]);

  // `roadmap` dragged out of `Projects` into `Design`: it moves to that category here too.
  const across = movedThere(before, { d6: { parent: "d0", position: 2 } });
  expect(chatMoves(across, workspace).filter((call) => call.args.ch === "tl:so.tilo.chat:c6")).toEqual([
    { app: "so.tilo.chat", action: "move_channel", args: { ch: "tl:so.tilo.chat:c6", category: CAT, at: 2 } },
  ]);

  // A bridge of one channel, and a server not joined yet, never rearrange Chat.
  expect(chatMoves({ ...after, only_channel: "d1" }, workspace)).toEqual([]);
  expect(chatMoves({ ...after, guild_id: "" }, workspace)).toEqual([]);
});

test("a move in Discord rearranges Chat, and the echo of the bridge's own order does not", async () => {
  const before = twoCategories();
  const moved = movedThere(before, { d2: { position: 0 }, d1: { position: 1 } });
  const workspace = fake({ account: before, resources: { "so.tilo.chat/conversations": inLine() } });
  const chatCalls = () => workspace.done.filter((call) => call.address.startsWith("so.tilo.chat#"));
  await carryFromDiscord({
    calls: callsOfFake(workspace),
    account: before,
    event: { source: "LAYOUT_CHANGED", payload: { fresh: false, channels: moved.channels } },
    fetch: async () => ({}),
  });
  expect(chatCalls().map((call) => call.args.ch ?? call.args.c)).toContain("tl:so.tilo.chat:c2");
  const first = chatCalls().find((call) => call.args.ch === "tl:so.tilo.chat:c2");
  expect(first).toEqual({
    address: "so.tilo.chat#move_channel",
    args: { ch: "tl:so.tilo.chat:c2", category: CAT, at: 0 },
  });

  // Someone swaps them here instead: the bridge asks Discord for the workspace's order, and
  // Discord's first layout event shows only half of it. That is the bridge's own order on its
  // way, never a move to copy back.
  const swapped = chat({
    categories: [
      ["c0", "Design", [["c2", "random", ""], ["c1", "general", ""]]],
      ["c5", "Projects", [["c6", "roadmap", ""]]],
    ],
    top: [["c7", "Lounge", true]],
  });
  const here = fake({ account: before, resources: { "so.tilo.chat/conversations": swapped } });
  await reconcile({ calls: callsOfFake(here), account: before, arranged: true });
  expect(here.requests.some((request) => request.url.endsWith("/guilds/123/channels") && request.method === "PATCH")).toBe(true);
  const half = movedThere(before, { d2: { position: 0 } });
  await carryFromDiscord({
    calls: callsOfFake(here),
    account: before,
    event: { source: "LAYOUT_CHANGED", payload: { fresh: false, channels: half.channels } },
    fetch: async () => ({}),
  });
  expect(here.done.filter((call) => call.address.startsWith("so.tilo.chat#move"))).toEqual([]);
  // Once Discord shows it whole, the order is settled there, and Chat lists it so already.
  await carryFromDiscord({
    calls: callsOfFake(here),
    account: half,
    event: { source: "LAYOUT_CHANGED", payload: { fresh: false, channels: moved.channels } },
    fetch: async () => ({}),
  });
  expect(here.done.filter((call) => call.address.startsWith("so.tilo.chat#move"))).toEqual([]);
});
