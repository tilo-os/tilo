// The program's tests drive it the way the launcher does: the real `tilo-sdk` client over a
// daemon connection that answers this computer's API from what a test holds. Discord's own
// servers — its REST and its gateway — are the only outside service a test fakes, so a call the
// SDK does not publish fails here as it fails on a device.

// The SDK is the runtime's own on a device, found through the launcher's NODE_PATH; a checkout
// names the build it has in TILO_SDK, so the tests run against that same client.
const { Tilo } = await import(process.env.TILO_SDK ?? "tilo-sdk");

/// One answer whose body arrives in one piece.
function reply(status, body) {
  const bytes = Buffer.isBuffer(body) ? body : Buffer.from(JSON.stringify(body ?? {}));
  let sent = false;
  return {
    status,
    headers: [["content-type", Buffer.isBuffer(body) ? "application/octet-stream" : "application/json"]],
    async next() {
      if (sent) return null;
      sent = true;
      return bytes;
    },
  };
}

/// A stream of `data:` events, each as the API sends one, read from `take` until it answers
/// nothing.
function streamReply(take) {
  return {
    status: 200,
    headers: [["content-type", "text/event-stream"]],
    async next() {
      const event = await take();
      return event === undefined ? null : Buffer.from(`data: ${JSON.stringify(event)}\n\n`);
    },
  };
}

function argumentsOf(body) {
  return body ? JSON.parse(Buffer.from(body).toString("utf8")) : {};
}

/// A workspace as the app's process reaches it. `handlers.read(path)`, `.act({path, action,
/// args})`, `.putContent(hash, bytes)`, `.getContent(hash)`, `.events(path, take)`, `.webCall`,
/// `.release`, `.find`, `.carry`, `.report`, `.heard` and `.said` answer what a test holds.
export function workspace(handlers = {}) {
  const connection = {
    workspace: "w",
    async request(method, target, headers, body) {
      const url = new URL(target, "http://daemon");
      const parts = url.pathname.split("/").filter(Boolean).map(decodeURIComponent);
      if (parts[0] !== "v1" || parts[1] !== "workspaces") {
        return reply(404, { error: { code: "not_found", message: target } });
      }
      const rest = parts.slice(3);
      if (rest[0] === "resources" && rest.length === 1) {
        // What is under a path: its rows, as a listing.
        const path = url.searchParams.get("path") ?? "";
        const rows = handlers.list ? await handlers.list(path) : [];
        return reply(200, { rows });
      }
      if (rest[0] === "resources") {
        // A resource path is segments of its own (`so.tilo.discord/accounts`), and an action's
        // call adds `actions/<action>` after it.
        const actions = rest.indexOf("actions", 1);
        if (actions > 0 && actions + 1 < rest.length) {
          const path = rest.slice(1, actions).join("/");
          const action = rest[actions + 1];
          const args = argumentsOf(body);
          // The vault's ask is one of the API's actions, as the SDK calls it.
          if (path === "vault/vault" && action === "ask" && handlers.ask) {
            const reference = await handlers.ask(args);
            return reply(200, { status: "done", result: { reference } });
          }
          const result = handlers.act ? await handlers.act({ path, action, args }) : { id: "made1" };
          return reply(200, { status: "done", result });
        }
        const path = rest.slice(1).join("/");
        const fields = handlers.read ? await handlers.read(path) : {};
        if (fields === undefined) {
          return reply(404, { error: { code: "not_found", message: `no resource at ${path}` } });
        }
        return reply(200, { path, kind: "", fields });
      }
      if (rest[0] === "events") {
        // One stream per call: `events(path)` answers the function its next event is read with,
        // so a watch keeps its place between the events it reads.
        const path = url.searchParams.get("path") ?? "";
        const next = handlers.events ? handlers.events(path) : () => undefined;
        return streamReply(next);
      }
      if (rest[0] === "contents" && method === "PUT") {
        const bytes = body ? Buffer.from(body) : Buffer.alloc(0);
        const content = handlers.putContent
          ? await handlers.putContent(rest[1], bytes, headers)
          : `tilo.content:${rest[1]}`;
        return reply(200, { content, offset: bytes.length });
      }
      if (rest[0] === "contents") {
        const bytes = handlers.getContent ? await handlers.getContent(rest[1]) : Buffer.alloc(0);
        return reply(200, bytes);
      }
      return reply(404, { error: { code: "not_found", message: target } });
    },
    async webCall(_workspace, args) {
      // The daemon's answer carries the web call's own answer as its result.
      const result = handlers.webCall ? await handlers.webCall(args) : { status: 200, body: "{}" };
      return { answer: { result } };
    },
    async release(_workspace, item) {
      return { answer: { secret: handlers.release ? await handlers.release(item) : "" } };
    },
    async find(_workspace, app, purpose) {
      const reference = handlers.find ? await handlers.find({ app, purpose }) : null;
      return { answer: reference ? { reference } : {} };
    },
    async carryCall(pair) {
      if (handlers.carry) await handlers.carry(pair);
      return { answer: {} };
    },
    async reportCall(report) {
      if (handlers.report) await handlers.report(report);
      return { answer: {} };
    },
    hearCall(speaker, opus) {
      return handlers.heard ? handlers.heard(speaker, opus) ?? null : null;
    },
    saidCall() {
      return handlers.said ? handlers.said() : { frames: [] };
    },
    async sayPresence(said) {
      if (handlers.sayPresence) await handlers.sayPresence(said);
      return { answer: {} };
    },
    composingAt(id) {
      return handlers.composing ? handlers.composing(id) : [];
    },
  };
  const tilo = new Tilo({ daemon: connection });
  return { tilo, client: tilo, workspace: tilo.workspace() };
}

/// What the workspace says, in the order it says it: a change of one record reaches the watch of
/// that record and the watch of the whole workspace, as the API sends it to every reader, and a
/// watch sees what was said before it opened as a device's record keeps it. `push(key, event)`
/// says one, `watch(path)` answers a stream's next-event function, and `close()` ends them.
export function eventLog() {
  let seq = 0;
  const said = [];
  const watches = new Set();
  let closed = false;
  return {
    push(key, event) {
      said.push({ seq: ++seq, key, event });
      for (const watch of watches) watch.wake();
    },
    watch(path) {
      const mine = path ?? "";
      const watch = { path: mine, cursor: 0, wake: () => {} };
      watches.add(watch);
      return async () => {
        for (;;) {
          const next = said.find(
            (entry) =>
              entry.seq > watch.cursor &&
              (entry.key === "" || entry.key === mine || mine === ""),
          );
          if (next) {
            watch.cursor = next.seq;
            return next.event;
          }
          if (closed) {
            watches.delete(watch);
            return undefined;
          }
          await new Promise((wake) => (watch.wake = wake));
        }
      };
    },
    close() {
      closed = true;
      for (const watch of watches) watch.wake();
    },
  };
}
