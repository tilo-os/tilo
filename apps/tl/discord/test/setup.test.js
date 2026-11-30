// Setting a server up from the app: the bot's token goes into the person's vault and only its
// address into the record, the bot's servers come from Discord's own answer, and a server's
// channels are read to choose the ones brought in.

import { test, expect } from "bun:test";
import { eventLog, workspace } from "./sdk.js";
import { ACCOUNTS, NOT_A_TOKEN, answerSetup, callsOf, released } from "../main.js";

const TOKEN = "MTIz.GxYz.abcdefghij0123456789AB";
const ITEM = `vault.item:${"a".repeat(32)}`;

/// What the bridge did: the calls it invoked and what it released from the vault.
function fakeWorkspace({ account, ask = ITEM, release = () => TOKEN, answer } = {}) {
  const done = [];
  const released = [];
  const asked = [];
  const events = eventLog();
  const sdk = workspace({
    read(path) {
      return path === ACCOUNTS ? { accounts: [account] } : undefined;
    },
    act({ path, action, args }) {
      const address = `${path.split("/")[0]}#${action}`;
      done.push({ address, args });
      return { id: "made1" };
    },
    events: (path) => events.watch(path),
    release(item) {
      released.push(item);
      return release(item, released.length);
    },
    ask(question) {
      asked.push(question);
      return ask;
    },
  });
  const fetch = async (url, init) => {
    const answer_ = answer?.(url, init) ?? { status: 404, body: "{}" };
    return {
      status: answer_.status,
      async text() {
        return typeof answer_.body === "string"
          ? answer_.body
          : JSON.stringify(answer_.body);
      },
    };
  };
  return { calls: callsOf(sdk.workspace), done, released, asked, fetch };
}

/// The account the setup writes into.
function account(wants, more = {}) {
  return {
    token_item: ITEM,
    setup_wants: wants,
    setup_ask: "press1",
    setup_person: "ada",
    sign_in_page: "https://discord.com/oauth2/authorize?client_id=1",
    ...more,
  };
}

test("the token's item goes into the record, and the token never leaves the vault", async () => {
  const workspace = fakeWorkspace({ account: account("token") });
  await answerSetup({ calls: workspace.calls, account: account("token"), fetch: workspace.fetch });

  // The person typed the token into the vault's own field: the program asked for it, and kept
  // only where the vault put it.
  expect(workspace.asked).toHaveLength(1);
  expect(workspace.asked[0].kind).toBe("key");
  expect(workspace.asked[0].belongsTo).toEqual(["https://discord.com"]);
  expect(workspace.asked[0].sentIn).toBe("header:Authorization:Bot");
  const kept = workspace.done.find((call) => call.address.endsWith("#keep_token"));
  expect(kept.args).toEqual({ ask: "press1", item: ITEM });
  for (const call of workspace.done) {
    expect(JSON.stringify(call)).not.toContain(TOKEN);
  }
  // Nothing reached Discord: the token was never in this process at all.
  expect(workspace.released).toHaveLength(0);
});

test("finding the bot's servers lists what Discord answered, as the press it answers", async () => {
  const workspace = fakeWorkspace({
    account: account("find"),
    answer: (url, init) => {
      expect(url).toBe("https://discord.com/api/v10/users/@me/guilds");
      expect(init.headers.authorization).toBe(`Bot ${TOKEN}`);
      return {
        status: 200,
        body: [
          { id: "123", name: "The Lounge" },
          { id: "456", name: "Design" },
          { name: "no id" },
        ],
      };
    },
  });
  await answerSetup({ calls: workspace.calls, account: account("find"), fetch: workspace.fetch });

  expect(workspace.released).toEqual([ITEM]);
  const found = workspace.done.find((call) => call.address.endsWith("#found_servers"));
  expect(found.args).toEqual({
    ask: "press1",
    servers: [
      { server_id: "456", name: "Design" },
      { server_id: "123", name: "The Lounge" },
    ],
  });
});

test("a server's channels come from Discord, as the app's record keeps them", async () => {
  const chosen = account("channels", { setup_server: "123" });
  const workspace = fakeWorkspace({
    account: chosen,
    answer: (url) => {
      expect(url).toBe("https://discord.com/api/v10/guilds/123/channels");
      return {
        status: 200,
        body: [
          { id: "1", name: "design", type: 0, parentId: "9", position: 2, topic: "looks" },
          { id: "2", name: "voice", type: 2, position: 3 },
          { id: "9", name: "Rooms", type: 4, position: 1 },
        ],
      };
    },
  });
  await answerSetup({ calls: workspace.calls, account: chosen, fetch: workspace.fetch });

  const found = workspace.done.find((call) => call.address.endsWith("#found_channels"));
  expect(found.args.ask).toBe("press1");
  expect(found.args.channels).toEqual([
    { channel_id: "1", kind: "text", name: "design", parent: "9", position: 2, topic: "looks", overwrites: [] },
    { channel_id: "2", kind: "voice", name: "voice", parent: null, position: 3, topic: "", overwrites: [] },
    { channel_id: "9", kind: "category", name: "Rooms", parent: null, position: 1, topic: "", overwrites: [] },
  ]);
});

test("a token Discord refuses is said in words the person can act on", async () => {
  const workspace = fakeWorkspace({
    account: account("find"),
    answer: () => ({ status: 401, body: {} }),
  });
  await answerSetup({ calls: workspace.calls, account: account("find"), fetch: workspace.fetch });

  const failed = workspace.done.find((call) => call.address.endsWith("#setup_failed"));
  expect(failed.args.ask).toBe("press1");
  expect(failed.args.problem).toContain("did not accept the bot's token");
});

test("a kept value that is no bot token is refused before it reaches Discord, and never said back", async () => {
  const pasted = "my discord password hunter2";
  const asked = [];
  const workspace = fakeWorkspace({
    account: account("find"),
    release: () => pasted,
    answer: (url) => {
      asked.push(url);
      return { status: 200, body: [] };
    },
  });
  const logged = [];
  await answerSetup({
    calls: workspace.calls,
    account: account("find"),
    fetch: workspace.fetch,
    log: (line) => logged.push(line),
  });

  expect(asked).toEqual([]);
  const failed = workspace.done.find((call) => call.address.endsWith("#setup_failed"));
  expect(failed.args.problem).toBe(NOT_A_TOKEN);
  expect(JSON.stringify(workspace.done)).not.toContain("hunter2");
  expect(logged.join("\n")).not.toContain("hunter2");
});

test("a token kept with the spaces it was pasted with is sent without them", async () => {
  let sent = null;
  const workspace = fakeWorkspace({
    account: account("find"),
    release: () => `  ${TOKEN}\n`,
    answer: (_url, init) => {
      sent = init.headers.authorization;
      return { status: 200, body: [] };
    },
  });
  await answerSetup({ calls: workspace.calls, account: account("find"), fetch: workspace.fetch });

  expect(sent).toBe(`Bot ${TOKEN}`);
});

test("the release is asked again once the person allowed the app to read the item", async () => {
  const waits = [];
  const calls = {
    async release(item) {
      if (waits.length === 0) {
        throw new Error(
          "so.tilo.discord may not read this vault item yet: your person is asked " +
            "whether it may, once. Call again once they allowed it.",
        );
      }
      expect(item).toBe(ITEM);
      return TOKEN;
    },
  };
  const token = await released(calls, ITEM, { wait: async (ms) => waits.push(ms) });
  expect(token).toBe(TOKEN);
  expect(waits).toEqual([2_000]);
});

