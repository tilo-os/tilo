// A person typing here shows as typing in the Discord channel their conversation pairs with,
// read from the system's presence by the conversation's address. The REST call and the presence
// reading are faked; the requests are the shapes Discord takes.

import { test, expect } from "bun:test";
import { DISCORD_TYPING_MS, TYPING_EVERY_MS, typingFromDiscord, typingToDiscord } from "../src/typing.js";

const CONVERSATION = "tl:so.tilo.chat:root-lmdoxbnn/c1";
const OTHER = "tl:so.tilo.chat:root-lmdoxbnn/c2";
const ADA = { person: "ada" };

/// The REST request the bridge would make for a conversation's channel, as the recording
/// `send` reads it.
function sentRequests(record) {
  return record.map((request) => ({
    method: request.method,
    url: request.url,
    hasBody: request.body !== undefined,
  }));
}

/// A bridge carrying `carried`, with who presence reads composing in each conversation set by
/// the test (`typing`), on a clock the test moves.
function looking({ carried = [{ path: CONVERSATION, channel: "d1" }], send } = {}) {
  const sent = [];
  const asked = [];
  const typing = {};
  const clock = { at: 0 };
  const look = typingToDiscord({
    rest: { tokenItem: "vault.item:bot", origin: "https://discord.com/api/v10" },
    conversations: () => carried,
    composing: async (path) => {
      asked.push(path);
      return typing[path] ?? [];
    },
    send:
      send ??
      (async (request) => {
        sent.push(request);
        return { answer: { result: {} } };
      }),
    now: () => clock.at,
  });
  return { look, sent, asked, typing, clock };
}

test("a person typing here is said in the channel their conversation pairs with", async () => {
  const { look, sent, asked, typing, clock } = looking();
  expect(await look()).toBe(0);
  typing[CONVERSATION] = [ADA];
  expect(await look()).toBe(1);
  expect(asked).toEqual([CONVERSATION, CONVERSATION]);
  expect(sentRequests(sent)).toEqual([
    { method: "POST", url: "https://discord.com/api/v10/channels/d1/typing", hasBody: false },
  ]);
  expect(sent[0].key).toBe("vault.item:bot");
  expect(sent[0].reason).toBe("a person typing in the workspace");
  // Still typing a moment later: Discord already shows it, so it is not asked again.
  clock.at = TYPING_EVERY_MS - 1;
  expect(await look()).toBe(0);
  // Ten seconds on, Discord has forgotten them: it is said again.
  clock.at = TYPING_EVERY_MS;
  expect(await look()).toBe(1);
  expect(sent).toHaveLength(2);
});

test("only the channel of the conversation someone types in is told", async () => {
  const { look, sent, asked, typing } = looking({
    carried: [
      { path: CONVERSATION, channel: "d1" },
      { path: OTHER, channel: "d2" },
      // A conversation whose channel the bridge cannot post in yet is not read at all.
      { path: "tl:so.tilo.chat:root-lmdoxbnn/c3", channel: null },
    ],
  });
  typing[OTHER] = [ADA, { person: "bo" }];
  expect(await look()).toBe(1);
  expect(asked).toEqual([CONVERSATION, OTHER]);
  expect(sent.map((request) => request.url)).toEqual(["https://discord.com/api/v10/channels/d2/typing"]);
});

test("stopping and typing again is said at once", async () => {
  const { look, sent, typing, clock } = looking();
  typing[CONVERSATION] = [ADA];
  await look();
  clock.at = 1_000;
  typing[CONVERSATION] = [];
  expect(await look()).toBe(0);
  clock.at = 1_500;
  typing[CONVERSATION] = [ADA];
  expect(await look()).toBe(1);
  expect(sent).toHaveLength(2);
});

test("a typing notice Discord refused is said again on the next look", async () => {
  const attempts = [];
  const { look, typing } = looking({
    send: async () => {
      attempts.push(1);
      if (attempts.length === 1) throw new Error("the request was rate limited");
    },
  });
  typing[CONVERSATION] = [ADA];
  expect(await look()).toBe(0);
  expect(await look()).toBe(1);
  expect(attempts).toHaveLength(2);
});

test("a presence reading that failed tells no channel, and is logged", async () => {
  const failures = [];
  const look = typingToDiscord({
    rest: { tokenItem: "vault.item:bot", origin: "https://discord.com/api/v10" },
    conversations: () => [{ path: CONVERSATION, channel: "d1" }],
    composing: async () => {
      throw new Error("the app's process ended");
    },
    send: async () => {
      throw new Error("nothing is sent");
    },
    log: (line) => failures.push(line),
  });
  expect(await look()).toBe(0);
  expect(failures).toEqual(["who is typing was not read: the app's process ended"]);
});

test("the bridge's own personas typing here are not carried back to Discord", async () => {
  const { look, sent, typing } = looking();
  typing[CONVERSATION] = [{ bot: "so.tilo.discord/discord:3001" }];
  expect(await look()).toBe(0);
  expect(sent).toEqual([]);
  typing[CONVERSATION] = [{ bot: "so.tilo.discord/discord:3001" }, ADA];
  expect(await look()).toBe(1);
});

/// Discord's typing as the bridge says it here, on a clock the test moves: the words it said.
function hearing() {
  const said = [];
  const clock = { at: 0 };
  const typing = typingFromDiscord({
    conversationOf: (channel) =>
      channel === "d1" ? { app: "so.tilo.chat", id: "root-lmdoxbnn/c1", kind: "TextChannel" } : null,
    say: async (word) => {
      said.push(word);
    },
    self: () => "9000",
    now: () => clock.at,
  });
  return { typing, said, clock };
}

const DANA = { service: "discord", account: "3001", name: "Dana" };
const IN_C1 = { Resource: { app: "so.tilo.chat", id: "root-lmdoxbnn/c1", kind: "TextChannel" } };

test("someone typing on Discord is said here as the bridge's persona until Discord stops saying it", async () => {
  const { typing, said, clock } = hearing();
  await typing.heard({ channel: "d1", user: "3001", name: "Dana" });
  expect(said).toEqual([{ key: IN_C1, payload: { Composing: { composing: true } }, persona: DANA }]);
  expect(said[0].persona).not.toHaveProperty("person");
  // Discord says it again while she types: nothing new here.
  clock.at = 8_000;
  await typing.heard({ channel: "d1", user: "3001", name: "Dana" });
  clock.at = 8_000 + DISCORD_TYPING_MS - 1;
  expect(await typing.look()).toBe(0);
  expect(said).toHaveLength(1);
  // Discord stopped saying it: she stopped.
  clock.at = 8_000 + DISCORD_TYPING_MS;
  expect(await typing.look()).toBe(1);
  expect(said.at(-1)).toEqual({ key: IN_C1, payload: { Composing: { composing: false } }, persona: DANA });
});

test("someone who sends on Discord stops typing here at once", async () => {
  const { typing, said } = hearing();
  await typing.heard({ channel: "d1", user: "3001", name: "Dana" });
  await typing.heard({ channel: "d1", user: "3001", sent: true });
  expect(said.map((word) => word.payload)).toEqual([
    { Composing: { composing: true } },
    { Composing: { composing: false } },
  ]);
  expect(await typing.look()).toBe(0);
});

test("the bot's own typing, and typing in a channel no conversation pairs with, say nothing", async () => {
  const { typing, said } = hearing();
  await typing.heard({ channel: "d1", user: "9000", name: "Tilo" });
  await typing.heard({ channel: "d2", user: "3001", name: "Dana" });
  await typing.heard({ channel: "d1", user: "", name: "Nobody" });
  expect(said).toEqual([]);
});
