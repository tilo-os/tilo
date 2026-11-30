// What an adopted server's layout means in the workspace and back: the pure planners for its
// channels, the order they stand in and the workspace's emoji. Each answers the calls to make,
// in the words the bridge's own guards take, so the same state gives the same calls and a test
// reads them. Nothing here calls Discord or writes a record; main.js carries each op through its
// guard, the vault and then the map or settle.

import { CHAT, mappings, mapping, observed } from "./plan.js";

/// `name` as Discord takes it for a channel of `kind`: text channels slugged, categories and
/// voice channels trimmed as written, never empty and never over 100 characters.
export function discordChannelName(kind, name) {
  if (kind !== "text" && kind !== "thread") {
    const trimmed = [...String(name ?? "").trim()].slice(0, 100).join("");
    return trimmed === "" ? "channel" : trimmed;
  }
  let slug = "";
  let dash = false;
  for (const c of String(name ?? "").toLowerCase()) {
    if (/[a-z0-9_]/i.test(c) && c.toLowerCase() === c) {
      if (dash && slug !== "") slug += "-";
      dash = false;
      slug += c;
    } else if (/\s/.test(c) || c === "-" || c === "." || c === "/") {
      dash = true;
    }
  }
  slug = [...slug].slice(0, 100).join("").replace(/-+$/, "");
  return slug === "" ? "channel" : slug;
}

/// Whether `mapping` was made by the bridge here.
const ours = (m) => (m?.origin ?? "tilo") === "tilo";

/// The next free position at the end of each list Discord sorts.
function positions(state) {
  const taken = new Map();
  return (kind, parent) => {
    const key = `${kind}:${parent ?? ""}`;
    if (!taken.has(key)) {
      const last = (state.channels ?? [])
        .filter((c) => c.kind === kind && (kind === "category" || (c.parent ?? null) === (parent ?? null)))
        .map((c) => Number(c.position ?? 0) + 1);
      taken.set(key, last.length ? Math.max(...last) : 0);
    }
    const at = taken.get(key);
    taken.set(key, at + 1);
    return at;
  };
}

/// The plan for an adopted server, given the workspace's Chat snapshot. `queued` names the
/// channels and categories made in an earlier pass of the same reconcile, whose echo is not in
/// the record yet: they are not made again.
export function layoutPlan(state, workspace, queued = new Set()) {
  const plan = { apply: [], delete: [], unmap: [] };
  if (state.ownership !== "adopted" || !state.guild_id) return plan;
  if (state.only_channel) return plan;
  parted(plan, state, workspace);
  if (state.mirror_channels) mirror(plan, state, workspace, queued);
  return plan;
}

/// A pair one side of which was deleted: the bridge lets go and keeps the side left over.
function parted(plan, state, workspace) {
  const has = (id) =>
    (workspace.channels ?? []).some((c) => c.id === id) ||
    (workspace.categories ?? []).some((c) => c.id === id);
  for (const m of mappings(state)) {
    if (m.kind !== "channel" && m.kind !== "category") continue;
    const tiloGone = !has(m.tilo);
    const discordGone = (state.vanished ?? []).includes(m.discord);
    if (!tiloGone && !discordGone) continue;
    if (
      tiloGone &&
      !discordGone &&
      ours(m) &&
      state.mirror_channels &&
      observed(state, m.discord)
    ) {
      plan.delete.push({ op: { op: "delete-channel", channel: m.discord } });
    }
    plan.unmap.push({ kind: m.kind, tilo: m.tilo, keep_apart: true });
    if (m.kind === "channel" && mapping(state, "webhook", m.tilo)) {
      plan.unmap.push({ kind: "webhook", tilo: m.tilo, keep_apart: false });
    }
  }
}

/// What the workspace made after the adoption is made in Discord, and what the bridge made
/// there follows the workspace's names.
function mirror(plan, state, workspace, queued) {
  const next = positions(state);
  for (const category of workspace.categories ?? []) {
    if ((state.tilo_only ?? []).includes(category.id) || queued.has(category.id)) continue;
    const name = discordChannelName("category", category.name);
    const spec = (id, position) => ({
      op: "apply-channel",
      channel_id: id,
      tilo: category.id,
      kind: "category",
      name,
      topic: "",
      parent: null,
      position,
    });
    const known = mapping(state, "category", category.id);
    if (!known) {
      plan.apply.push({ kind: "category", op: spec(null, next("category", null)) });
    } else if (ours(known)) {
      const seen = observed(state, known.discord);
      if (seen && seen.name !== name) {
        plan.apply.push({ kind: "category", op: spec(seen.channel_id, seen.position ?? 0) });
      }
    }
  }
  for (const channel of (workspace.channels ?? []).filter((c) => !c.archived)) {
    if ((state.tilo_only ?? []).includes(channel.id) || queued.has(channel.id)) continue;
    let parent = null;
    if (channel.category) {
      const known = mapping(state, "category", channel.category);
      // A category made in an earlier pass of this reconcile is joined by its mapping: Discord
      // told the bridge its id, whether or not the observed layout has reached it yet.
      if (known && !(state.vanished ?? []).includes(known.discord)) parent = known.discord;
      else if (!known && (state.tilo_only ?? []).includes(channel.category)) parent = null;
      else continue; // Its category is made first; this channel follows on the next pass.
    }
    const kind = channel.voice ? "voice" : "text";
    const name = discordChannelName(kind, channel.name);
    const topic = channel.voice ? "" : String(channel.topic ?? "");
    const spec = (id, position, seen) => ({
      op: "apply-channel",
      channel_id: id,
      tilo: channel.id,
      kind,
      name,
      topic,
      parent: seen ? (seen.parent ?? null) : parent,
      position,
    });
    const known = mapping(state, "channel", channel.id);
    if (!known) {
      plan.apply.push({ kind: "channel", op: spec(null, next(kind, parent), null) });
    } else if (ours(known)) {
      const seen = observed(state, known.discord);
      if (seen && (seen.name !== name || String(seen.topic ?? "") !== topic)) {
        plan.apply.push({ kind: "channel", op: spec(seen.channel_id, seen.position ?? 0, seen) });
      }
    }
  }
}

// ---- order -------------------------------------------------------------------------------

/// What Discord sorts together among one parent's channels.
function classOf(kind) {
  if (kind === "text") return "text";
  if (kind === "voice") return "voice";
  return null;
}

/// The bridged categories and channels both sides know, in the workspace's order: each with its
/// id here, its Discord id, and the category a channel is listed under on both sides.
function shared(state, workspace) {
  const live = (kind, tilo) => {
    const m = mapping(state, kind, tilo);
    if (!m || (state.vanished ?? []).includes(m.discord)) return null;
    return m.discord;
  };
  const items = [];
  for (const category of workspace.categories ?? []) {
    const discord = live("category", category.id);
    if (discord) items.push({ tilo: category.id, discord, class: null, parent: null, category: null });
  }
  for (const channel of (workspace.channels ?? []).filter((c) => !c.archived)) {
    const discord = live("channel", channel.id);
    if (!discord) continue;
    let parent = null;
    if (channel.category) {
      parent = live("category", channel.category);
      if (parent === null && !(state.tilo_only ?? []).includes(channel.category)) continue;
    }
    items.push({
      tilo: channel.id,
      discord,
      class: channel.voice ? "voice" : "text",
      parent,
      category: channel.category ?? null,
    });
  }
  return items;
}

/// The items both sides can show where they are: a channel Discord lists under a category the
/// bridge does not carry is left out.
function comparable(items, state) {
  const categories = new Set(items.filter((i) => i.class === null).map((i) => i.discord));
  return items.filter((i) => {
    if (i.class === null) return true;
    const parent = spot(state, i.discord, i.parent).parent;
    return parent === null || categories.has(parent);
  });
}

/// Where Discord has `id`: under its parent (none at the top level), at its position. One Discord
/// does not show yet stands where the workspace has it.
const spot = (state, id, parent) => {
  const seen = observed(state, id);
  if (!seen) return { parent: parent ?? null, position: 0 };
  return { parent: seen.parent || null, position: Number(seen.position ?? 0) };
};

const order = (id, at) => [Number(at.position), id.length, id];

function sortList(list) {
  return [...list].sort((a, b) => {
    const [ap, al, ai] = order(a.id, a.spot);
    const [bp, bl, bi] = order(b.id, b.spot);
    return ap - bp || al - bl || (ai < bi ? -1 : ai > bi ? 1 : 0);
  });
}

function tiloOrder(items) {
  const categories = [];
  const lists = new Map();
  for (const item of items) {
    if (item.class === null) categories.push(item.discord);
    else {
      const key = `${item.parent ?? ""}:${item.class}`;
      lists.set(key, [...(lists.get(key) ?? []), item.discord]);
    }
  }
  return { categories, lists };
}

function discordOrder(items, state) {
  const categories = [];
  const lists = new Map();
  for (const item of items) {
    const at = spot(state, item.discord, item.parent);
    if (item.class === null) categories.push({ id: item.discord, spot: at });
    else {
      const key = `${at.parent ?? ""}:${item.class}`;
      lists.set(key, [...(lists.get(key) ?? []), { id: item.discord, spot: at }]);
    }
  }
  return {
    categories: sortList(categories).map((c) => c.id),
    lists: new Map([...lists].map(([key, list]) => [key, sortList(list).map((c) => c.id)])),
  };
}

const sameList = (a, b) =>
  a.length === b.length && a.every((value, index) => value === b[index]);

function sameOrder(a, b) {
  if (!sameList(a.categories, b.categories)) return false;
  const keys = new Set([...a.lists.keys(), ...b.lists.keys()]);
  for (const key of keys) {
    if (!sameList(a.lists.get(key) ?? [], b.lists.get(key) ?? [])) return false;
  }
  return true;
}

/// Discord's list with the bridged places given the workspace's order.
function fill(full, wanted, bridged) {
  const next = [...wanted];
  const out = [];
  for (const id of full) {
    if (bridged.has(id)) {
      if (next.length) out.push(next.shift());
    } else out.push(id);
  }
  return out.concat(next);
}

/// The order that puts Discord in the workspace's order; null when it already is.
export function orderPlan(state, workspace) {
  if (!state.guild_id || state.only_channel || !state.mirror_channels) return null;
  const items = comparable(shared(state, workspace), state);
  const discord = discordOrder(items, state);
  const tilo = tiloOrder(items);
  if (sameOrder(discord, tilo)) return null;
  const bridged = new Set(items.map((i) => i.discord));
  const everything = [];
  for (const channel of state.channels ?? []) {
    const cls = classOf(channel.kind);
    if (channel.kind === "category") everything.push({ id: channel.channel_id, cls: null, parent: null, position: Number(channel.position ?? 0) });
    else if (cls) everything.push({ id: channel.channel_id, cls, parent: channel.parent || null, position: Number(channel.position ?? 0) });
  }
  for (const item of items) {
    if (!observed(state, item.discord)) {
      const at = spot(state, item.discord, item.parent);
      everything.push({ id: item.discord, cls: item.class, parent: at.parent, position: at.position });
    }
  }
  const list = (cls, parent) =>
    everything
      .filter((c) => c.cls === cls && (cls === null || c.parent === parent))
      .sort((a, b) => {
        const [ap, al, ai] = order(a.id, a);
        const [bp, bl, bi] = order(b.id, b);
        return ap - bp || al - bl || (ai < bi ? -1 : ai > bi ? 1 : 0);
      })
      .map((c) => c.id);
  const at = (index) => index;
  const op = { op: "arrange-channels", categories: [], channels: [] };
  if (!sameList(discord.categories, tilo.categories)) {
    fill(list(null, null), tilo.categories, bridged).forEach((id, index) => {
      const now = spot(state, id, null);
      if (now.position !== at(index)) op.categories.push({ category: id, position: at(index) });
    });
  }
  const keys = new Set([...discord.lists.keys(), ...tilo.lists.keys()]);
  for (const key of keys) {
    const wanted = tilo.lists.get(key) ?? [];
    if (sameList(discord.lists.get(key) ?? [], wanted)) continue;
    const sep = key.indexOf(":");
    const parent = key.slice(0, sep) || null;
    const cls = key.slice(sep + 1);
    fill(list(cls, parent), wanted, bridged).forEach((id, index) => {
      const now = spot(state, id, parent);
      if (now.position !== at(index) || (now.parent ?? null) !== parent) {
        op.channels.push({ channel: id, parent, position: at(index) });
      }
    });
  }
  return op.categories.length || op.channels.length ? op : null;
}

/// `state` with the places the orders in `asked` gave laid over what Discord shows: an order the
/// bridge sent reaches Discord as one update per channel, so until Discord shows it whole its
/// layout events are its echo, never a move made there.
function overlaid(state, asked) {
  const places = new Map();
  for (const op of asked ?? []) {
    for (const place of op.categories ?? []) places.set(place.category, { parent: null, position: place.position });
    for (const place of op.channels ?? []) places.set(place.channel, { parent: place.parent ?? null, position: place.position });
  }
  if (places.size === 0) return state;
  const channels = (state.channels ?? []).map((channel) => {
    const place = places.get(channel.channel_id);
    return place ? { ...channel, parent: place.parent ?? "", position: place.position } : channel;
  });
  return { ...state, channels };
}

/// Whether Discord's layout `channels` shows every place `op` asked for. A channel gone
/// meanwhile is waited for no longer.
export function shownWhole(channels, op) {
  const at = (id, parent, position) => {
    const seen = (channels ?? []).find((channel) => channel.channel_id === id);
    return !seen || ((seen.parent || null) === (parent ?? null) && Number(seen.position ?? 0) === position);
  };
  return (
    (op.categories ?? []).every((place) => at(place.category, null, place.position)) &&
    (op.channels ?? []).every((place) => at(place.channel, place.parent, place.position))
  );
}

/// Whether the bridge carries the server's order at all.
const ordered = (state) => Boolean(state.guild_id) && !state.only_channel;

/// Whether someone moved a bridged channel or category in Discord between the layout `before`
/// and the one just reported, `after`. The orders in `asked` are laid over both, so the echo of
/// the bridge's own order is no move.
export function movedInDiscord(before, after, workspace, asked = []) {
  if (!ordered(after)) return false;
  const items = shared(after, workspace);
  const orderOf = (state) => {
    const seen = overlaid(state, asked);
    return discordOrder(comparable(items, seen), seen);
  };
  return !sameOrder(orderOf(before), orderOf(after));
}

/// Chat arranged as Discord lists the bridged categories and channels, with the orders in
/// `asked` laid over Discord's layout: Chat's move calls, in order, or none when Chat lists them
/// so already. A channel Discord lists at the top stays in a category of the workspace's own.
export function chatMoves(state, workspace, asked = []) {
  if (!ordered(state)) return [];
  const seen = overlaid(state, asked);
  const items = comparable(shared(seen, workspace), seen);
  const discord = discordOrder(items, seen);
  if (sameOrder(discord, tiloOrder(items))) return [];
  const byDiscord = new Map(items.map((item) => [item.discord, item]));
  const moves = [];
  discord.categories.forEach((id, at) => {
    const item = byDiscord.get(id);
    if (item) moves.push({ app: CHAT, action: "move_category", args: { c: item.tilo, at } });
  });
  const placed = new Map();
  for (const parent of [null, ...discord.categories]) {
    for (const cls of ["text", "voice"]) {
      for (const id of discord.lists.get(`${parent ?? ""}:${cls}`) ?? []) {
        const item = byDiscord.get(id);
        if (!item) continue;
        const category = item.parent === parent ? item.category : (byDiscord.get(parent)?.tilo ?? null);
        const key = category ?? "";
        const at = placed.get(key) ?? 0;
        placed.set(key, at + 1);
        moves.push({ app: CHAT, action: "move_channel", args: { ch: item.tilo, category, at } });
      }
    }
  }
  return moves;
}

// ---- emoji -------------------------------------------------------------------------------

/// Whether Discord takes `name` for a custom emoji.
export function validEmojiName(name) {
  return typeof name === "string" && /^[a-z0-9_]{2,32}$/i.test(name);
}

/// A workspace emoji's name in Discord: itself, since both sides name emoji alike, with
/// anything else made an underscore and the length brought within 2 to 32.
export function discordEmojiName(name) {
  let named = [...String(name ?? "")]
    .map((c) => (/[a-z0-9_]/i.test(c) ? c : "_"))
    .slice(0, 32)
    .join("");
  while (named.length < 2) named += "_";
  return named;
}

/// What the server's emoji need to match the workspace's `wanted` ([{name, picture, image}]):
/// deletes run before uploads, so a picture replaced under the same name frees its slot first.
export function emojiPlan(state, wanted) {
  const plan = { deletes: [], applies: [] };
  if (!state.guild_id || state.only_channel || !state.bot_user) return plan;
  const uploaded = mappings(state).filter((m) => m.kind === "emoji");
  const ours = new Set(uploaded.map((m) => m.discord));
  const want = new Map(
    (wanted ?? [])
      .filter((e) => validEmojiName(e.name))
      .map((e) => [e.name, e]),
  );
  const done = new Set();
  const gone = [];
  for (const m of uploaded) {
    const picture = want.get(m.tilo);
    if (picture && (m.picture == null || m.picture === "" || m.picture === picture.picture)) {
      done.add(m.tilo);
    } else gone.push(m);
  }
  const unmade = (name) => !done.has(name) && !mapping(state, "emoji", name);
  for (const m of gone) {
    const renamed = m.picture
      ? [...want.values()].find((e) => e.picture === m.picture && unmade(e.name))
      : null;
    if (renamed && !want.has(m.tilo)) {
      done.add(renamed.name);
      plan.applies.push({
        was: m.tilo,
        picture: renamed.picture,
        image: renamed.image,
        op: {
          op: "apply-emoji",
          emoji_id: m.discord,
          name: discordEmojiName(renamed.name),
          picture: renamed.picture,
          tilo: renamed.name,
        },
      });
    } else {
      plan.deletes.push({ op: { op: "delete-emoji", emoji: m.discord, tilo: m.tilo } });
    }
  }
  const replaced = new Set(plan.deletes.map((d) => d.op.tilo));
  for (const [name, emoji] of want) {
    if (done.has(name) || (mapping(state, "emoji", name) && !replaced.has(name))) continue;
    // The server's own emoji of that name stands for it.
    const theirs = (state.emojis ?? []).find((e) => e.name === discordEmojiName(name));
    if (theirs && !ours.has(theirs.emoji_id)) continue;
    plan.applies.push({
      was: null,
      picture: emoji.picture,
      image: emoji.image,
      op: {
        op: "apply-emoji",
        emoji_id: null,
        name: discordEmojiName(name),
        picture: emoji.picture,
        tilo: name,
      },
    });
  }
  return plan;
}
// ---- channels a change names -------------------------------------------------------------

/// Whether a workspace change is one that rearranges Chat's conversations: a change of the
/// conversations root, or of a channel, category or thread the bridge knows. A message's change
/// names a record whose id is a conversation and an item under `messages/`, which is not one.
export function layoutChanged(state, event) {
  return (event?.resources ?? []).some((r) => {
    if (r?.app !== "so.tilo.chat" || typeof r.item !== "string") return false;
    if (r.record === "conversations") return true;
    if (r.item.includes("messages/") || r.item.startsWith("messages")) return false;
    const id = r.item.split("/").pop();
    const ids = new Set([
      ...(state.channels ?? []).map((c) => c.channel_id),
      ...mappings(state)
        .filter((m) => m.kind === "channel" || m.kind === "category" || m.kind === "thread")
        .map((m) => m.discord),
    ]);
    return ids.has(id) || ids.has(r.item);
  });
}

/// Whether a workspace change names its people: a change of the workspace package's published
/// members root (`workspace/members`, read as `workspace.members.people`), however the feed
/// names its record or the path it is read by.
export function membersChanged(event) {
  return (event?.resources ?? []).some((r) => {
    if (r?.app !== "tilo.workspace") return false;
    const record = String(r.record ?? "");
    const path = String(r.path ?? "");
    return (
      record === "members" ||
      record === "workspace/members" ||
      record.endsWith("/members") ||
      path === "workspace" ||
      path === "workspace/members"
    );
  });
}

/// Whether a workspace change names its emoji.
export function emojiChanged(event) {
  return (event?.resources ?? []).some(
    (r) =>
      r?.app === "so.tilo.chat" &&
      (String(r.record ?? "").includes("tilo.workspace.emoji") ||
        String(r.path ?? "").includes("tilo.workspace.emoji")),
  );
}
