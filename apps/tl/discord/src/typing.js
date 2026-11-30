// Typing in a conversation this bridge carries shows as typing in the Discord channel it pairs
// with. Who is typing is read from the system's presence by the conversation's published
// address: the same fold a window drawing the conversation shows as "… is typing".
//
// Someone typing on Discord is said here as the bridge's persona for them, "Name (Discord)", in
// the conversation their channel pairs with: never as the person here their account is linked
// to, nor as anyone else here. The bridge's own personas typing here are not carried back.

import { typing } from "./rest.js";

/// The app whose personas are the people this bridge carries in.
const BRIDGE = "so.tilo.discord";

/// Whether `member` (presence's member JSON) is one of this bridge's personas: someone typing
/// on Discord, whose typing is Discord's already.
function ownPersona(member) {
  return typeof member?.bot === "string" && member.bot.startsWith(`${BRIDGE}/`);
}

/// How often Discord is told someone keeps typing: it forgets after ten seconds, and an API
/// asked faster than that is rate limited.
export const TYPING_EVERY_MS = 10_000;

/// What the people typing in the conversations the bridge carries become in Discord: Discord's
/// typing endpoint in the channel each pairs with, said once per `every` milliseconds while
/// anyone types there, and at once when someone starts again after everyone stopped.
///
/// `conversations` lists `{ path, channel }` for each conversation carried, by the published
/// address the bridge keeps it under (`tl:<app>:<id>`), `composing(path)` answers who composes
/// in one now (the SDK's presence lane), `send` hands a request to the
/// vault's web call, and `now` is the clock, so a test drives all four. Each call of the answer
/// looks once, and says how many channels it told.
export function typingToDiscord({
  rest,
  conversations,
  composing,
  send,
  every = TYPING_EVERY_MS,
  now = () => Date.now(),
  log = () => {},
}) {
  const said = new Map();
  return async function look() {
    let told = 0;
    const carried = conversations();
    for (const path of said.keys()) {
      if (!carried.some((conversation) => conversation.path === path)) said.delete(path);
    }
    for (const { path, channel } of carried) {
      if (typeof path !== "string" || path === "" || !channel) continue;
      let typists;
      try {
        typists = await composing(path);
      } catch (error) {
        log(`who is typing was not read: ${error?.message ?? error}`);
        return told;
      }
      if (Array.isArray(typists)) typists = typists.filter((member) => !ownPersona(member));
      if (!Array.isArray(typists) || typists.length === 0) {
        said.delete(path);
        continue;
      }
      const at = now();
      if (at - (said.get(path) ?? Number.NEGATIVE_INFINITY) < every) continue;
      said.set(path, at);
      try {
        await send(typing(rest, channel));
        told += 1;
      } catch (error) {
        // The next look says it again: a typing notice that failed is no one's to answer.
        said.delete(path);
        log(`typing was not shown in Discord: ${error?.message ?? error}`);
      }
    }
    return told;
  };
}

/// How long Discord shows someone typing after it last said they type: it says so again about
/// every ten seconds while they keep typing, and says nothing when they stop.
export const DISCORD_TYPING_MS = 10_000;

/// What someone typing on Discord becomes here: the bridge's persona for them, said typing in the
/// conversation their channel pairs with, until Discord stops saying they type or they send. A
/// Discord user is never said as the person here their account is linked to, nor as anyone else
/// here: presence names them "Name (Discord)" and credits the bridge.
///
/// `conversationOf(channel)` answers the conversation a Discord channel or thread is carried to
/// (`{ app, id, kind }`), or nothing; `say` hands a presence word to the SDK's presence lane;
/// `self` is the bot's own user id, whose typing is the bridge's own; `now` is the clock. The
/// answer's `heard(event)` takes a `typingStart` or a message, and `look()`, called often, says
/// the ones who stopped.
export function typingFromDiscord({
  conversationOf,
  say,
  self = () => null,
  lasts = DISCORD_TYPING_MS,
  now = () => Date.now(),
  log = () => {},
}) {
  // Who types where, by `channel:user`: the persona, the conversation's key, and when it ends.
  const typing = new Map();
  const word = (key, persona, composing) =>
    Promise.resolve(say({ key, payload: { Composing: { composing } }, persona })).catch((error) =>
      log(`typing on Discord was not said here: ${error?.message ?? error}`),
    );
  const stop = async (at) => {
    const held = typing.get(at);
    if (!held) return;
    typing.delete(at);
    await word(held.key, held.persona, false);
  };
  return {
    /// Discord says `user` types in `channel` (`typingStart`), or sent a message there.
    async heard({ channel, user, name, sent = false }) {
      const account = String(user ?? "");
      if (!account || account === String(self() ?? "")) return;
      const at = `${channel}:${account}`;
      if (sent) {
        await stop(at);
        return;
      }
      const conversation = conversationOf(String(channel ?? ""));
      if (!conversation) return;
      const persona = { service: "discord", account, name: String(name || "Someone") };
      const key = { Resource: { app: conversation.app, id: conversation.id, kind: conversation.kind } };
      const held = typing.get(at);
      typing.set(at, { key, persona, until: now() + lasts });
      if (!held || held.persona.name !== persona.name) await word(key, persona, true);
    },
    /// Say those Discord stopped saying type, and how many.
    async look() {
      const at = now();
      const ended = [...typing].filter(([, held]) => held.until <= at).map(([where]) => where);
      for (const where of ended) await stop(where);
      return ended.length;
    },
  };
}
