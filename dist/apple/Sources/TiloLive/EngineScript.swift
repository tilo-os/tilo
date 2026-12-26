import Foundation

/// The script that joins Tilo's page to the engine. It runs in the page's main frame at the
/// start of every document and does nothing on another origin, so no other site's content
/// reaches the engine through it.
///
/// It tells the engine where the page stands on its site's entry page and when what the page shows
/// changed, and it hands the engine the page's own mount: the actions the page publishes and
/// the one entry that invokes them, which is the entry the palette, agents and assistive
/// technology use. It holds no key and reads none: the device's key stays where the page
/// keeps it.
public enum EngineScript {
    /// The name the page posts to: `webkit.messageHandlers.tiloLive`.
    public static let name = "tiloLive"

    /// Whether what a mount beside the page says it opened is among the routes the page names,
    /// one line `route APP/DOCUMENT: STATE;` each. It is text of the script: a function of the
    /// app, what the mount opened and the page's lines. An app's own document of the workspace
    /// is what a mount with no document named opens. Such a mount says its record is
    /// `@tilo:package-primary`, a name that never travels: the page's line for it holds no
    /// document at all (`route so.tilo.chat/: ready;`). A mount that names nothing it opened
    /// has nothing to wait for.
    static let joined = #"""
    (app, opened, routes) => typeof opened !== 'string'
            || String(routes).includes(`${app}/${opened === '@tilo:package-primary' ? '' : opened}:`)
    """#

    /// What a program built for a simulator, and no other, adds to the script. A simulator of a
    /// phone offers WebKit no graphics adapter, and Tilo's page, which draws with one, stops
    /// there before it mounts anything. So such a program says that it has none to offer
    /// (`html: true` on what it hands the page before the page starts), and the page shows its
    /// one app as HTML; a thing mounted beside the page is asked for as HTML too (`dom: true`). The
    /// app's way in, a pairing and a conversation can then be driven in a simulator. What
    /// stands there is HTML: how a phone draws, and its keyboard over what it draws, is seen on
    /// a phone alone.
    ///
    /// The compiler's own condition decides, and nothing a program is told as it starts or
    /// while it lives. In a program for a phone or a Mac both are empty: neither word is in
    /// it, and its script reads as it does without them. Each says in the script why it is
    /// there, which also makes it long enough to stand in a program as text: whoever looks
    /// through a built program for these sentences finds them in a simulator's alone.
    #if targetEnvironment(simulator)
    static let simulator = (says: " html: true, /* a simulator offers the page no graphics adapter */",
                            mounts: "dom: true, /* shown as HTML in a simulator */ ")
    #else
    static let simulator = (says: "", mounts: "")
    #endif

    /// - Parameters:
    ///   - origin: the one site whose page may speak to the engine.
    ///   - unseen: the page is shown to nobody as it starts. A web view that is in no window
    ///     calls its page hidden and never asks it for a frame, and Tilo's page is in only once
    ///     it drew one. So an unseen page's frames are driven by a clock, slowly: it draws for
    ///     nobody, only to go on living. `__tiloLive.seen(true)` hands the frames back to the
    ///     screen while a person looks at the view.
    ///   - pass: what the script takes an ask of the person's own providers with: the engine
    ///     made it and hands it in with every such ask. Without one no such ask is taken.
    ///   - providers: the providers of the person's own the script asks for the engine; an ask
    ///     of any other is refused.
    ///   - device: what this device is called where its person lets it in and lists their
    ///     devices. Empty leaves the name to the page, which says the browser and the system.
    public static func source(origin: String, unseen: Bool, pass: String = "", providers: [String] = [],
                              device: String = "") -> String {
        let listed = (try? JSONSerialization.data(withJSONObject: providers)).flatMap { String(data: $0, encoding: .utf8) } ?? "[]"
        return source
            .replacingOccurrences(of: "%JOINED%", with: joined)
            .replacingOccurrences(of: "%ORIGIN%", with: literal(origin))
            .replacingOccurrences(of: "%NAME%", with: name)
            .replacingOccurrences(of: "%UNSEEN%", with: unseen ? "true" : "false")
            .replacingOccurrences(of: "%PASS%", with: literal(pass))
            .replacingOccurrences(of: "%PROVIDERS%", with: listed)
            .replacingOccurrences(of: "%SIMULATOR_SAYS%", with: simulator.says)
            .replacingOccurrences(of: "%SIMULATOR_MOUNTS%", with: simulator.mounts)
            // Last, so that nothing a name holds is read as one of the places above.
            .replacingOccurrences(of: "%DEVICE%", with: literal(String(device.prefix(64))))
    }

    static func literal(_ text: String) -> String {
        let data = try? JSONSerialization.data(withJSONObject: text, options: [.fragmentsAllowed])
        return data.flatMap { String(data: $0, encoding: .utf8) } ?? "\"\""
    }

    /// The authenticated task actions share the device's status observer
    /// with Files. This part of the bridge needs neither a page nor a window.
    static let handoffTransport = #"""
    // Observe the original invocation. A lost receipt is never a reason to
    // repeat a write, or to accept an answer for a different invocation.
    const settled = async (answer, current = () => true) => {
      const deadline = Date.now() + 85_000;
      let unknowns = 0;
      while (current(answer) && answer?.invocation && typeof device.status === 'function' && Date.now() < deadline) {
        if (['accepted', 'progress', 'item'].includes(answer.state)) {
          unknowns = 0; const before = Date.now();
          answer = await device.status(answer.invocation);
          if (Date.now() - before < 100 && ['accepted', 'progress', 'item'].includes(answer?.state)) await new Promise(r => setTimeout(r, 200));
        } else if (answer.state === 'unknown' && unknowns < 3) {
          unknowns++; await new Promise(r => setTimeout(r, 500));
          if (!current(answer)) break;
          answer = await device.status(answer.invocation);
        } else break;
      }
      return answer;
    };
    const handoffs = new Set(['submit_assignment', 'recent_assignments', 'assignment_status', 'request_review', 'answer_assignment', 'continue_assignment', 'recover_assignment']);
    // A selection belongs to the device and workspace where it was captured.
    // Only the person's handoff verbs are reachable, never the worker's receipt verbs.
    const handoff = async (given, request) => {
      const provider = 'so.tilo.tasks';
      if (!holds(given) || !handoffs.has(request?.action)) return unknown(provider, 'handoff');
      const {person, workspace, action, id, invocation, arguments: args} = request;
      const here = () => device && person && workspace && device.person === person && device.workspace === workspace;
      if (!here()) return noDevice();
      const submitting = action === 'submit_assignment';
      const root = submitting || action === 'recent_assignments';
      if (!invocation || (root ? id !== null : typeof id !== 'string' || !id.startsWith('root-')) ||
          (submitting && args?.independent !== true) ||
          ((submitting || action === 'request_review') && (args?.who?.agent?.person !== person || args.submission !== invocation))) {
        return unknown(provider, action);
      }
      const resource = root ? `tl:${provider}` : `tl:${provider}:${id}`;
      try {
        const current = answer => here() && answer?.invocation === invocation;
        const answer = await settled(await device.invoke({provider, address: {resource, action}}, args, {invocation}), current);
        if (!current(answer)) return JSON.stringify({error: {code: 'unanswered'}});
        if (answer.state === 'cancelled') return JSON.stringify({error: {code: 'cancelled', reason: answer.message ?? ''}});
        return JSON.stringify({ok: without({state: answer.state, error: answer.error ?? null,
          value: answer.state === 'succeeded' ? answer.output?.value ?? null : null}, '')});
      } catch (error) { return JSON.stringify({error: failure(error)}); }
    };
    """#

    #if os(macOS)
    private static let learningApprovals = FullAnalysisReview.Approval.allCases.map { literal($0.rawValue) }.joined(separator: ",")
    #else
    private static let learningApprovals = ""
    #endif

    private static let source = #"""
    (() => {
      'use strict';
      if (location.origin !== %ORIGIN% || window.top !== window || globalThis.__tiloLive) return;
      const post = message => {
        try { webkit.messageHandlers.%NAME%.postMessage(message); } catch { /* no engine listens */ }
      };

      // Frames. While nobody sees the page a clock asks for them, twenty times a second at
      // most; while someone does, the screen asks, as in any browser. The page is never told
      // it is hidden: it is the person's device whether or not anyone looks at it.
      const screen = {request: window.requestAnimationFrame.bind(window), cancel: window.cancelAnimationFrame.bind(window)};
      let unseen = %UNSEEN%;
      const frames = new Map();
      let lastFrame = 0;
      const ask = (id, callback) => {
        const run = time => { frames.delete(id); callback(typeof time === 'number' ? time : performance.now()); };
        frames.set(id, unseen ? {callback, timer: setTimeout(run, 50)} : {callback, frame: screen.request(run)});
      };
      window.requestAnimationFrame = callback => {
        const id = ++lastFrame;
        ask(id, callback);
        return id;
      };
      window.cancelAnimationFrame = id => {
        const held = frames.get(id);
        if (!held) return;
        frames.delete(id);
        if (held.timer !== undefined) clearTimeout(held.timer); else screen.cancel(held.frame);
      };
      const seen = now => {
        if (unseen === !now) return;
        unseen = !now;
        // A frame asked of a screen that no longer shows the page would never come.
        if (unseen) for (const [id, held] of [...frames]) if (held.frame !== undefined) { screen.cancel(held.frame); ask(id, held.callback); }
      };
      Object.defineProperty(document, 'visibilityState', {get: () => 'visible', configurable: true});
      Object.defineProperty(document, 'hidden', {get: () => false, configurable: true});

      // Where the page stands on its site's entry page, said once per change: the page writes it on
      // its root element (`data-entry`, `data-arrival`, `data-pairing-code`) and in its status line.
      const root = document.documentElement;
      let mount;
      let said = '';
      // What the page asks before it pairs a device (web/entry-page.mjs, `pairingAgree`): a card
      // of its own that says whose device this becomes, which server adds it and what follows,
      // with its two ways on. The app shows its person these sentences; nothing here answers.
      const whoseCard = () => {
        const card = document.querySelector('.tilo-entry-card[data-card="pair-whose"]');
        const buttons = card ? [...card.querySelectorAll('button')] : [];
        const go = buttons.find(button => button.classList.contains('tilo-entry-primary'));
        const stop = buttons.find(button => button !== go);
        return go && stop ? {card, go, stop} : null;
      };
      const asking = () => {
        const found = whoseCard();
        if (!found) return null;
        const words = element => (element?.textContent ?? '').trim().slice(0, 600);
        return {heading: words(found.card.querySelector('h2')), go: words(found.go), stop: words(found.stop),
          said: [...found.card.querySelectorAll('p')].map(words).filter(Boolean).slice(0, 8)};
      };
      const state = () => {
        const data = root.dataset;
        const now = {
          kind: 'state', entry: data.entry ?? '', arrival: data.arrival ?? '', code: data.pairingCode ?? '',
          // Why the page stopped, as the page itself names the case: its failure screen's
          // (`data-failure`, web/failure-screen.mjs), and that its server turned its open
          // session away (`data-refusal`, web/session-refusal.mjs). Names of cases, never words.
          failure: (data.failure ?? '').slice(0, 64), refusal: (data.refusal ?? '').slice(0, 64),
          // How the page's connection to its server stands, as the page itself names it
          // (`data-connection`, web/connection-status.mjs): `offline` once it is cut. A name
          // of a case, never words.
          connection: (data.connection ?? '').slice(0, 64),
          // A page that cannot draw empties its status line and says why in a card.
          status: ((document.getElementById('status')?.textContent ?? '')
            || (data.entry === 'unsupported' ? document.querySelector('.tilo-entry-card[data-card="renderer"] p')?.textContent ?? '' : '')).slice(0, 400),
          // What the page's failure screen offers to read or copy under its sentence
          // (`#arrival-failure-text`, web/failure-screen.mjs): what the page makes of the stop,
          // the server, the step, the error and the page's build, never a token, key or
          // certificate. Said only while the page shows them.
          details: (data.failure && !document.getElementById('arrival-failure-details')?.hidden
            ? document.getElementById('arrival-failure-text')?.textContent ?? '' : '').slice(0, 2000),
          route: location.pathname + location.hash.split('?')[0], mounted: Boolean(mount), ask: asking(),
        };
        const text = JSON.stringify(now);
        if (text === said) return;
        said = text;
        post(now);
      };
      new MutationObserver(state).observe(root,
        {attributes: true, attributeFilter: ['data-entry', 'data-arrival', 'data-pairing-code', 'data-failure', 'data-refusal',
          'data-connection']});
      // Which look the page draws in, light or dark: the theme its person has in Tilo, as the
      // page itself says it on its root element whenever a mount takes a theme (`data-look`,
      // page_theme.rs). The name of one of two cases, never words: a page that says neither
      // is not heard, and a look is said once per change.
      let looked = '';
      const look = () => {
        const now = root.dataset.look ?? '';
        if (now === looked || (now !== 'dark' && now !== 'light')) return;
        looked = now;
        post({kind: 'look', dark: now === 'dark'});
      };
      new MutationObserver(look).observe(root, {attributes: true, attributeFilter: ['data-look']});
      look();
      const ready = () => {
        const status = document.getElementById('status');
        if (status) new MutationObserver(state).observe(status, {childList: true, characterData: true, subtree: true});
        // The page's cards are children of its body: the one that says it cannot draw may come
        // a moment after the page said that it stopped.
        if (document.body) new MutationObserver(state).observe(document.body, {childList: true});
        state();
      };
      if (document.readyState === 'loading') addEventListener('DOMContentLoaded', ready, {once: true}); else ready();
      addEventListener('hashchange', state);

      // What the page shows changed: its own description of itself for assistive technology
      // did. Said at once, by the page's own message to the engine and by no timer of the page:
      // a page nobody sees gets its timers late, by up to a second, and an answer that is being
      // written is shown piece by piece. The engine takes the words that come while its
      // listener reads as one word.
      const changed = () => post({kind: 'changed'});
      // Tilo's page says `tiloChanges` at every frame it draws and at every word of its
      // session: many times a second while nothing happens. What its device heard and which
      // documents it holds is what `tiloChannels` reads as, so only when that moved is the
      // word handed on, and then at once. What arrives in a document the device holds already
      // does not always move it, so while the app expects a change (it just changed something
      // itself, or an agent is at work on what it shows) every word is handed on.
      let heard = '';
      let expecting = 0;
      const expect = ms => { expecting = Math.max(expecting, Date.now() + Math.min(Math.max(Number(ms) || 0, 0), 60000)); };
      const perhaps = () => {
        if (Date.now() < expecting) { changed(); return; }
        let now = heard;
        try { now = String(globalThis.tiloChannels()); } catch { /* said at the page's next word */ }
        if (now === heard) return;
        heard = now;
        changed();
      };
      let watching;
      let listening;
      const watch = () => {
        watching?.disconnect();
        watching = undefined;
        listening?.();
        listening = undefined;
        // A page that says what it published is listened to (`tiloChanges`, web/changes.mjs).
        // One that does not yet is watched where it describes itself.
        const weighs = typeof globalThis.tiloChannels === 'function';
        // What the device has heard so far is where it starts from: the first read is asked for below.
        if (weighs) { try { heard = String(globalThis.tiloChannels()); } catch { /* weighed at the page's first word */ } }
        const told = globalThis.tiloChanges?.listen?.(weighs ? perhaps : changed);
        if (typeof told === 'function') listening = told;
        if (mount?.semantics) {
          watching = new MutationObserver(changed);
          watching.observe(mount.semantics, {subtree: true, childList: true, characterData: true, attributes: true});
        }
        state();
        changed();
      };
      // The page names its mount `tiloMount` once it is in. Hearing the name being given
      // needs no clock.
      Object.defineProperty(globalThis, 'tiloMount', {
        configurable: true, enumerable: true,
        get: () => mount,
        set: next => { mount = next; queueMicrotask(watch); },
      });

      // A refusal reads `code: reason`.
      const failure = error => {
        const text = String(error?.message ?? error);
        const at = text.indexOf(': ');
        const code = typeof error?.code === 'string' ? error.code : at > 0 ? text.slice(0, at) : 'failed';
        return {code, reason: at > 0 && code === text.slice(0, at) ? text.slice(at + 2) : text};
      };

      const lives = new Map(), pendingElements = new Map(), cancelledPending = new Set(), activeLayout = new Map();
      const holdingNow = new Set(), lastFrames = new Map(), pendingFrames = new Map(), lastTitles = new Map(), reports = new Map();
      let frameFlush = 0, instance = 100, generation = 0;
      const report = id => {
        const t = reports.get(id) ?? {mounting: 0, failed: 0, refused: 0};
        const live = lives.get(id);
        post({kind: 'live-report', id, mounting: t.mounting, failed: t.failed, refused: t.refused, mounted: !!live,
          document: holdingNow.has(id) ? live?.document ?? null : null});
      };
      // A requested app or a title cannot identify a document. Withdraw the
      // match as soon as the renderer leaves that record, even in the same mount.
      const presented = (id, live, status) => {
        const record = status?.record, root = '@tilo:package-primary';
        // A launcher can acquire a detail only through the app's own typed
        // renderer. An explicit record mount always requires the original ID.
        if (status?.phase !== 'presented' || status.captureProtected || status.capture_protected ||
            typeof record !== 'string' || !record || record === root ||
            (status.app != null && status.app !== live.app) || id !== 'record:' + live.app + ':' + live.record ||
            (live.record === root ? !live.native || status.app !== live.app : live.record !== record)) return null;
        const date = status.updatedAt ? Date.parse(status.updatedAt) : NaN;
        return {reference: 'record:' + live.app + ':' + record,
          atMs: Number.isSafeInteger(date) && date > 0 ? date : null};
      };
      const updateDocument = (id, live, status) => {
        const doc = presented(id, live, status);
        if (live.document?.reference === doc?.reference && live.document?.atMs === doc?.atMs &&
            live.revision === status?.revision) return;
        live.revision = status?.revision;
        live.document = doc && {...doc, generation: ++generation};
        report(id);
      };
      const baseStyle = 'position:fixed;background:#121214;';
      const styleFor = spec => {
        if (spec?.visible === true && spec.holds === true) {
          const box = spec.width > 0 && spec.height > 0
            ? `left:${Math.round(spec.x)}px;top:${Math.round(spec.y)}px;width:${Math.round(spec.width)}px;height:${Math.round(spec.height)}px;right:auto;bottom:auto;`
            : 'inset:0;left:0;top:0;width:100%;height:100%;';
          return `${baseStyle}${box}z-index:60;pointer-events:auto;display:block;visibility:visible`;
        }
        if (spec?.visible === true && spec.holds === false) {
          const w = Math.max(1, Math.round(Number(spec.width) || 0)), h = Math.max(1, Math.round(Number(spec.height) || 0));
          return `${baseStyle}left:0;top:0;width:${w}px;height:${h}px;right:auto;bottom:auto;z-index:40;pointer-events:none;display:block;visibility:visible`;
        }
        return `${baseStyle}left:0;top:0;width:0;height:0;right:auto;bottom:auto;z-index:10;pointer-events:none;display:none;visibility:hidden`;
      };
      const hiddenPendingStyle = `${baseStyle}left:0;top:0;width:320px;height:240px;right:auto;bottom:auto;visibility:hidden;pointer-events:none;z-index:10;display:block`;
      const isLivePicture = id => { const s = activeLayout.get(id); return Boolean(s && s.visible === true && s.holds === false); };
      const applyLayout = () => {
        const nextHolders = [];
        for (const [name, live] of lives) {
          const spec = activeLayout.get(name), wasHolding = holdingNow.has(name), isHolding = Boolean(spec?.visible === true && spec.holds === true);
          live.element.style.cssText = styleFor(spec);
          if (wasHolding && !isHolding) { holdingNow.delete(name); report(name); try { live.mount.editor?.blur?.(); } catch {} }
          if (isHolding) nextHolders.push([name, live, wasHolding]);
        }
        for (const [name, el] of pendingElements) {
          const spec = activeLayout.get(name);
          el.style.cssText = spec?.visible === true ? styleFor(spec) : hiddenPendingStyle;
        }
        for (const name of [...holdingNow]) if (!lives.has(name)) holdingNow.delete(name);
        for (const [name, , wasHolding] of nextHolders) {
          holdingNow.add(name);
          if (!wasHolding) report(name);
        }
        if (nextHolders.length === 1 && !nextHolders[0][2]) { try { nextHolders[0][1].mount.editor?.focus?.(); } catch {} }
      };
      const place = id => {
        const el = document.createElement('div');
        el.dataset.tiloLive = id;
        const planned = activeLayout.get(id);
        el.style.cssText = planned?.visible === true ? styleFor(planned) : hiddenPendingStyle;
        document.body.append(el);
        return el;
      };
      // Whether what a mount beside the page opened is among what the page itself holds
      // (`EngineScript.joined`).
      const joined = %JOINED%;
      // A page that offers `tiloOpen(element, {app, record, newDocument, instance})` mounts
      // beside itself. One that does not yet is reached through its own modules: the mount
      // the page itself calls, told the page's own profile, device, workspace and peer.
      const beside = async (element, what) => {
        if (typeof globalThis.tiloOpen === 'function') return globalThis.tiloOpen(element, {...what, fillScreen: false});
        const hint = document.querySelector('link[rel="modulepreload"][href]')?.href;
        const scope = globalThis.tiloRouter?.route?.target?.scope;
        const kept = Object.keys(sessionStorage).find(name => name.startsWith('tilo-device-slot:'));
        if (!hint || scope?.kind !== 'workspace' || !kept) throw new Error('not-open: The page holds no workspace to show this in');
        if (Number(sessionStorage.getItem(kept)) !== 0) throw new Error('not-open: The page is not the first of its browser');
        const base = new URL('.', hint).href;
        const [host, peers] = await Promise.all([import(new URL('host.mjs', base).href), import(new URL('peer.mjs', base).href)]);
        const profile = kept.slice('tilo-device-slot:'.length);
        const device = peers.profileDevice(profile, localStorage, 0);
        let last;
        // The page's peer is the first its runtime started, unless it started another first.
        for (const runtimeId of [1, 2, 3]) {
          try {
            const made = await host.mountDesktop(element, {...what, %SIMULATOR_MOUNTS%profile, device, workspace: scope.workspace,
              fillScreen: false, peer: {runtimeId, origin: scope.host, workspace: scope.workspace}});
            const record = made.state()?.record;
            const routes = globalThis.tiloChannels?.() ?? '';
            if (made.state()?.phase !== 'failed' && joined(what.app, record, routes)) return made;
            last = new Error(`failed: ${made.state()?.error ?? 'The record did not join the workspace'}`);
            await made.cleanup().catch(() => {});
          } catch (error) { last = error; }
        }
        throw last;
      };
      const front = id => {
        for (const [name, spec] of activeLayout) if (name !== id && spec.holds) activeLayout.set(name, {...spec, holds: false, visible: false});
        if (id != null) {
          const ex = activeLayout.get(id);
          activeLayout.set(id, ex?.holds ? {...ex, visible: true} : {id, x: 0, y: 0, width: 0, height: 0, holds: true, visible: true});
        }
        applyLayout();
      };
      const live = id => (id ? lives.get(id)?.mount : mount);
      const sizes = new Map();
      const sized = (id, status) => {
        const asks = status?.content, none = !asks || asks.width === 0 || asks.height === 0;
        if (!none && (!Number.isFinite(asks.width) || !Number.isFinite(asks.height))) return;
        const now = none ? 'none' : `${Math.ceil(asks.width)}x${Math.ceil(asks.height)}`;
        if (sizes.get(id) === now) return;
        sizes.set(id, now);
        post(none ? {kind: 'live', id} : {kind: 'live', id, width: Math.ceil(asks.width), height: Math.ceil(asks.height)});
      };
      const flushFrames = () => {
        frameFlush = 0;
        const items = [...pendingFrames].filter(([id]) => isLivePicture(id)).map(([id, seq]) => ({id, seq}));
        pendingFrames.clear();
        if (items.length) post({kind: 'live-drawn', items});
      };
      const observed = (id, element, status) => {
        const held = lives.get(id);
        if (held?.element !== element && pendingElements.get(id) !== element) return;
        if (held) updateDocument(id, held, status);
        sized(id, status);
        const count = status?.frames;
        if (typeof count === 'number' && Number.isFinite(count) && count > (lastFrames.get(id) ?? -1)) {
          lastFrames.set(id, count);
          if (isLivePicture(id)) {
            pendingFrames.set(id, count);
            if (!frameFlush) frameFlush = window.requestAnimationFrame(flushFrames);
          }
        }
        if (typeof status?.windowTitle === 'string') {
          const title = status.windowTitle.trim().slice(0, 240);
          if (title && lastTitles.get(id) !== title) { lastTitles.set(id, title); post({kind: 'live-title', id, title}); }
        }
      };
      // Chat shows the view one message carries, alone: the view `view` of the message's own
      // item, opened by the action the item offers for it. The message is named and never its
      // view's text, so whose code the view is and what it reads stays Chat's to say.
      const alone = async (shown, view) => {
        const message = String(view?.message ?? '');
        if (!/^[A-Za-z0-9._:-]{1,128}$/.test(message)) throw new Error('unknown_action: no such message');
        const item = `/messages/${message}`;
        for (let tries = 0; ; tries++) {
          let listed = [];
          try { listed = shown.actions() ?? []; } catch { /* the mount is still coming in */ }
          const open = listed.find(action => action.view?.id === 'view' && action.view.open_action === action.address?.action
            && String(action.address?.resource ?? '').endsWith(item));
          if (open) { await shown.invokeAction(open.address.resource, open.address.action, {}, {confirm: false}); return; }
          // A message further back is offered once it is addressed.
          if (tries >= 12) { await shown.invokeAction(`chat.workspace${item}`, 'show-view', {}, {confirm: false}); return; }
          await new Promise(done => setTimeout(done, 250));
        }
      };

      let ownerSync = false;
      // The device's own entry. A page that knows a native app may hold it hands this over once
      // it is in (web/native-host.mjs): its asks of the workspace's host as the person on this
      // device. It is kept in this script's own scope and on no global, and only the first of
      // a document is taken, so nothing that runs later puts another in its place.
      let device, fullReview = false, legacyReview = false;
      Object.defineProperty(globalThis, 'tiloNativeHost', {value: Object.freeze({
        // What this device is called where its person lets it in: the app's name for it.
        name: %DEVICE%,%SIMULATOR_SAYS%
        device(entry) {
          if (device || !entry || typeof entry.invoke !== 'function') return;
          device = entry;
          ownerSync = Object.isFrozen(entry) && Object.getOwnPropertyDescriptor(entry, 'analysisOwnerSync')?.value === true;
          fullReview = entry.analysisFullVersion === 3;
          // The old peer publishes this fixed capability only on an admitted
          // device. Missing or unfamiliar versions alone prove nothing.
          legacyReview = Object.isFrozen(entry) && !('analysisFullVersion' in entry) &&
            Object.getOwnPropertyDescriptor(entry, 'analysisOnceVersion')?.value === 1;
        },
      })});
      // The pass is this engine's own: the engine made it and hands it in with every ask of
      // the person's providers. It stands here, in no function a page's script could print.
      const pass = %PASS%;
      const providers = new Set(%PROVIDERS%);
      const agentActions = new Set(['read', 'create-agent']);
      // Files actions on the workspace's own file tree (`app.so.tilo.file-explorer#open`, `#new-folder`, `#write-file`).
      const fileActions = new Set(['open', 'new-folder', 'write-file']);
      // An app's own document of the workspace, as the workspace's server names what it offers
      // of one: the app and nothing after it. Under any longer name the server offers nothing of it.
      const ownDocument = app => `record:${app}:`;
      // The chain the workspace's tracker keeps its issues in (Tasks' `tasks.issues`), as every
      // device of the workspace names it, and what is asked of it for the app.
      const issues = 'chain:derived:issues@derived:default@tab:0000000000000000';
      const issueActions = new Set(['read', 'create', 'place', 'comment']);
      const holds = given => {
        if (typeof given !== 'string' || !pass || given.length !== pass.length) return false;
        let differs = 0;
        for (let at = 0; at < pass.length; at++) differs |= given.charCodeAt(at) ^ pass.charCodeAt(at);
        return differs === 0;
      };
      // What crosses to the app: never the protected value that went in, wherever an answer
      // carries it, and no text under a name that only ever holds a secret.
      const secretNames = new Set(['secret', 'password', 'passphrase', 'apikey', 'api_key', 'privatekey', 'private_key',
        'token', 'accesstoken', 'access_token', 'refreshtoken', 'refresh_token']);
      const without = (value, hidden) => {
        if (typeof value === 'string') return hidden && value.includes(hidden) ? value.split(hidden).join('') : value;
        if (Array.isArray(value)) return value.map(item => without(item, hidden));
        if (!value || typeof value !== 'object') return value;
        const kept = {};
        for (const [name, field] of Object.entries(value)) {
          if (typeof field === 'string' && secretNames.has(name.toLowerCase())) continue;
          kept[name] = without(field, hidden);
        }
        return kept;
      };
      const unknown = (provider, action) =>
        JSON.stringify({error: {code: 'unknown_action', reason: `no action addressed by (${provider}, ${action})`}});
      const noDevice = () =>
        JSON.stringify({error: {code: 'unavailable', reason: 'This page hands a native app no way to its person\'s own providers'}});
      const snapshotFields = new Map([['snapshot-options', null], ['snapshot-context', 'lookup'], ['assess', 'snapshot']]);
      const snapshots = new Map();
      const sameSession = scope => device && scope.person && scope.workspace &&
        device.person === scope.person && device.workspace === scope.workspace;
      \#(handoffTransport)
      // The steps of putting one or more files into the workspace this page is in (`put` below).
      const putSteps = new Set(['offered', 'begin', 'append', 'finish', 'many']);
      const mailSetup = new Set(['list', 'find-servers', 'add-mail', 'add-mail-with-item']);

      Object.defineProperty(globalThis, '__tiloLive', {value: Object.freeze({
        seen,
        // The app expects what the page holds to change within `ms`.
        expect(ms) { expect(ms); return true; },
        // One of the person's own providers on their host, asked for the app's own code alone:
        // with this engine's pass, and of the providers the engine names. `hidden` is a field
        // of the argument and what the person typed into a protected field for it.
        async person(given, provider, resource, action, argument, hidden, scope, owner) {
          if (!holds(given) || !providers.has(provider)) return unknown(provider, action);
          if (!device) return noDevice();
          const secret = hidden && typeof hidden.value === 'string' ? hidden.value : '';
          const accounts = provider === 'tilo.accounts';
          const review = provider === 'so.tilo.assistant' && resource === 'assistant.context';
          const learning = review && (action === 'analysis-offer' || action === 'analyze-once');
          const originCheck = learning && action === 'analysis-offer' && argument?.checkNoteOrigin === 'appleNotes';
          // Pin support at admission. A change during this page cannot turn
          // a private status check into a generic, uncorrelated read.
          const briefing = review && owner && action === 'status' && fullReview;
          const sync = review && action === 'sync';
          const scopedSync = sync && owner && ownerSync;
          if (sync) {
            // Earlier v3 pages correlate status but silently send sync as a
            // generic action. Only the original, revisionless shape can use them.
            if (Object.hasOwn(argument ?? {}, 'scanRevision') && (!scopedSync || !owner.scan)) return unknown(provider, action);
            const legacy = owner?.scan && !fullReview && !ownerSync && argument?.platform === 'macos' &&
              Array.isArray(argument.enabledSources) && !argument.enabledSources.includes('notes');
            if (owner && (hidden || (!legacy && (!fullReview || device.analysisFullVersion !== 3)))) return unknown(provider, action);
          }
          if (briefing && (device.analysisFullVersion !== 3 || hidden || Object.keys(argument ?? {}).length)) {
            return unknown(provider, action);
          }
          if (learning) {
            // This local result describes only the loaded page. It is never a
            // decision from the host, a submission result or an origin proof.
            if (legacyReview && owner && sameSession(owner) && action === 'analysis-offer' &&
                argument?.version === 3 && Object.keys(argument).length === 1 && hidden == null) {
              return JSON.stringify({error: {code: 'legacy_analysis_page'}});
            }
            if (!owner || !fullReview || device.analysisFullVersion !== 3 || argument?.version !== 3) return unknown(provider, action);
            const count = Object.keys(argument).length;
            if (action === 'analysis-offer' ? count !== (originCheck ? 2 : 1) || hidden != null :
                count !== 3 || ![\#(learningApprovals)].includes(argument.approval) ||
                !Number.isSafeInteger(argument.expiresAtMs) || argument.expiresAtMs <= Date.now() ||
                hidden?.field !== 'offerId' || !secret.trim()) return unknown(provider, action);
          }
          if (review && action === 'distill' && (owner || argument?.retryId !== undefined) &&
              (!owner || Object.keys(argument ?? {}).length !== 1 || hidden ||
               !(typeof argument?.holdIntro === 'boolean' || (typeof argument?.retryId === 'string' && argument.retryId.trim())))) return unknown(provider, action);
          if (owner && (!review || !sameSession(owner))) return JSON.stringify({error: {code: 'session_changed'}});
          if (accounts && (resource !== 'accounts' || !mailSetup.has(action) ||
              (action === 'add-mail' ? hidden?.field !== 'password' || !secret : hidden != null))) {
            return unknown(provider, action);
          }
          const snapshot = provider === 'tilo.initiative' && resource === 'proposals' && snapshotFields.has(action);
          if (snapshot !== !!scope) return unknown(provider, action);
          let controller;
          if (snapshot) {
            const field = snapshotFields.get(action);
            if (device.snapshotCancellation !== true) return unknown(provider, action);
            if (!sameSession(scope)) return JSON.stringify({error: {code: 'session_changed'}});
            if (!scope.token || snapshots.has(scope.token) || Object.keys(argument ?? {}).length ||
                (field ? hidden?.field !== field || !secret : hidden != null)) return unknown(provider, action);
            controller = new AbortController();
            snapshots.set(scope.token, {scope, controller});
          }
          try {
            const plain = snapshot || (argument && Object.keys(argument).length) ? argument : null;
            const sender = device, person = sender.person, workspace = sender.workspace;
            // The versioned peer follows this invocation to completion. Never
            // replay a submission or observe an unrelated generic receipt.
            const strict = learning || briefing || scopedSync ? Object.freeze({strict: true, invocation: crypto.randomUUID()}) : undefined;
            let answer = await sender.invoke({provider, address: {resource, action}},
              hidden ? {...(argument ?? {}), [hidden.field]: secret} : plain,
              controller ? {signal: controller.signal} : strict);
            if (strict) {
              const value = answer?.output?.value;
              if (device !== sender || !sameSession(owner) || sender.analysisFullVersion !== 3 ||
                  answer?.invocation !== strict.invocation || answer.state !== 'succeeded' || answer.error != null ||
                  !value || (briefing && owner.scan && !ownerSync && Object.hasOwn(value, 'scanRevision')) ||
                  // Older v3 peers can pass a learning decision through as status.
                  // Reject its top-level keys before the extensible status decoder drops them.
                  ((briefing || scopedSync) && ['state', 'reason', 'facts', 'offerId', 'approval', 'notesScope', 'maxCalls', 'dayLimitMicros', 'noteOrigin', 'checkNoteOrigin']
                    .some(key => Object.hasOwn(value, key))) ||
                  (learning && (value.state === 'noteOriginSupported') !== originCheck) ||
                  (learning && value.state === 'fullOffered' && (action !== 'analysis-offer' || value.version !== 3 ||
                    value.maxCalls !== 7 || !Number.isSafeInteger(value.recordedAtMs) ||
                    !Number.isSafeInteger(value.expiresAtMs) || !Number.isSafeInteger(value.parts) ||
                    (value.dayLimitMicros !== 'unmetered' && !Number.isSafeInteger(value.dayLimitMicros)))) ||
                  (learning && value.state === 'learned' && !Number.isSafeInteger(value.facts))) {
                return JSON.stringify({error: {code: 'unanswered'}});
              }
              return JSON.stringify({ok: {state: 'succeeded', value}});
            }
            if (accounts || owner) {
              // A login or a review can outlast the first reply. Follow that receipt only.
              const id = answer?.invocation;
              const current = reply => device === sender && sender.person === person && sender.workspace === workspace && reply?.invocation === id;
              answer = await settled(answer, current);
              if (!current(answer)) return JSON.stringify({error: {code: 'unanswered'}});
              // Only the correlated v3 status above can establish a revision
              // for a scan. An older page may still read a legacy status.
              if (review && owner && action === 'status' && Object.hasOwn(answer?.output?.value ?? {}, 'scanRevision')) {
                return JSON.stringify({error: {code: 'unanswered'}});
              }
            }
            if (snapshot && !sameSession(scope)) return JSON.stringify({error: {code: 'session_changed'}});
            if (snapshot && (controller.signal.aborted || answer?.state === 'cancelled')) {
              return JSON.stringify({error: {code: 'cancelled'}});
            }
            return JSON.stringify({ok: without({state: answer?.state ?? null, value: answer?.output?.value ?? null,
              error: answer?.error ?? null}, secret)});
          } catch (error) {
            if (learning || briefing || scopedSync) return JSON.stringify({error: {code: 'unanswered'}});
            return JSON.stringify({error: without(failure(error), secret)});
          }
          finally { if (snapshot) snapshots.delete(scope.token); }
        },
        abortSnapshot(given, token) {
          if (!holds(given)) return;
          const pending = snapshots.get(token);
          if (pending && sameSession(pending.scope)) pending.controller.abort();
        },
        // Whose device this is and the workspace it stands in, as the page's session says it.
        whose(given) {
          if (!holds(given)) return unknown('tilo.device', 'whose');
          if (!device) return noDevice();
          return JSON.stringify({ok: {person: device.person ?? null, workspace: device.workspace ?? null}});
        },
        // The person's own workspace on this host, which the host makes when it is first asked for.
        async own(given) {
          if (!holds(given)) return unknown('tilo.device', 'own');
          if (!device) return noDevice();
          try {
            const own = await device.ownWorkspace();
            return JSON.stringify({ok: {id: own?.id ?? null, name: own?.name ?? null, origin: own?.origin ?? null}});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        // Which of the documents the app follows changed in the workspace, as the entry of this
        // device says it (its `changed`): their names and where to ask on from,
        // never what one of them holds. The page holds the ask, ten seconds at most.
        async followed(given, of, after, waitMs) {
          if (!holds(given)) return unknown('tilo.device', 'changed');
          if (!device) return noDevice();
          if (typeof device.changed !== 'function') return unknown('tilo.device', 'changed');
          try {
            const told = await device.changed({of, after: typeof after === 'string' && after ? after : null, waitMs: Number(waitMs) || 0});
            const named = (Array.isArray(told?.changed) ? told.changed : []).slice(0, 256)
              .filter(one => typeof one?.app === 'string' && typeof one?.document === 'string')
              .map(one => ({app: one.app, document: one.document}));
            return JSON.stringify({ok: {changed: named, cursor: typeof told?.cursor === 'string' ? told.cursor : ''}});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        // One of the person's files goes into the workspace this page is in, a piece at a
        // time, through what the page hands a native app for it (`put`): `begin` with the
        // file's size, `append` with a piece as base64 text at the offset the piece before it
        // ended, `finish` for what the workspace keeps the file under. `offered` asks nothing
        // of anyone: it says whether this page hands such a way at all. Only the app's own
        // code reaches this, with the engine's pass. What is answered is the page's answer to
        // the step and nothing of a piece; nothing of one is posted to the engine or kept.
        async put(given, step, of) {
          if (!holds(given) || !putSteps.has(step)) return unknown('tilo.content', 'put');
          if (!device) return noDevice();
          const put = device.put;
          if (!put || ![put.begin, put.append, put.finish].every(one => typeof one === 'function')) return unknown('tilo.content', 'put');
          try {
            if (step === 'offered') return JSON.stringify({ok: true});
            if (step === 'begin') return JSON.stringify({ok: {upload: (await put.begin(of?.size))?.upload ?? null}});
            if (step === 'append') return JSON.stringify({ok: {written: (await put.append(of?.upload, of?.offset, of?.piece))?.written ?? null}});
            if (step === 'many') {
              if (typeof put.many !== 'function') return unknown('tilo.content', 'put-many');
              return JSON.stringify({ok: {contents: (await put.many(of?.files ?? []))?.contents ?? []}});
            }
            return JSON.stringify({ok: {content: (await put.finish(of?.upload))?.content ?? null}});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        // A file a message carries is fetched by a link: an address on this page's own site
        // that serves the content for a short time, which the page hands a native app for it
        // (`link`). With nothing named it asks nothing of anyone: it says whether this page
        // hands such a way at all. Only the app's own code reaches this, with the engine's
        // pass. The link is the answer and nothing else here: it is posted to nobody, kept
        // nowhere and said to no log.
        async link(given, of) {
          if (!holds(given)) return unknown('tilo.content', 'link');
          if (!device) return noDevice();
          if (typeof device.link !== 'function') return unknown('tilo.content', 'link');
          if (of === null || of === undefined) return JSON.stringify({ok: true});
          try {
            const link = await device.link(String(of.content ?? ''), String(of.name ?? ''));
            return JSON.stringify({ok: {path: String(link?.path ?? ''), expiresInSecs: Number(link?.expiresInSecs) || 0}});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        // The person's answer to what the page asks before it pairs, handed on as a press of
        // the page's own button. Only the app's own code reaches this, with the engine's
        // pass, and the app calls it only from its person's press.
        pairing(given, goOn) {
          const found = holds(given) ? whoseCard() : null;
          if (!found) return false;
          (goOn === true ? found.go : found.stop).click();
          return true;
        },
        // The agents the workspace keeps (Chat's `chat.agent`), asked of the workspace's server
        // as the person on this device. The native adapter supports roster reads and creation.
        async agents(given, action, argument, item, owner) {
          const named = item === null || item === undefined || (typeof item === 'string' && /^[A-Za-z0-9._-]{1,128}$/.test(item));
          if (!holds(given) || !agentActions.has(action) || !named || (item && action !== 'read')) return unknown('chat.agent', action);
          if (!device) return noDevice();
          const provider = ownDocument('so.tilo.chat');
          try {
            if (owner && !sameSession(owner)) return JSON.stringify({error: {code: 'session_changed'}});
            const sender = device;
            const answer = await sender.invoke({provider, address: {resource: item ? `chat.agent/agents/${item}` : 'chat.agent', action}},
              argument && Object.keys(argument).length ? argument : null);
            if (owner && (device !== sender || !sameSession(owner))) return JSON.stringify({error: {code: 'session_changed'}});
            return JSON.stringify({ok: without({state: answer?.state ?? null, value: answer?.output?.value ?? null,
              error: answer?.error ?? null}, '')});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        async files(given, action, argument) {
          if (!holds(given) || !fileActions.has(action)) return unknown('so.tilo.file-explorer', action);
          if (!device?.workspace) return noDevice();
          const normErr = err => {
            if (!err) return null;
            if (typeof err === 'string') return {code: 'failed', message: err};
            if (typeof err.code === 'string' || typeof err.message === 'string') return {code: String(err.code ?? 'failed'), message: String(err.message ?? '')};
            const [variant, body] = Object.entries(err)[0] ?? [];
            return variant ? {code: variant.toLowerCase(), message: String(typeof body === 'string' ? body : (body?.reason ?? body?.message ?? variant))} : {code: 'failed', message: String(err)};
          };
          try {
            const answer = await settled(await device.invoke({provider: `workspace:${device.workspace}`, address: {resource: 'app.so.tilo.file-explorer', action}},
              argument && Object.keys(argument).length ? argument : null));
            return JSON.stringify({ok: without({state: answer?.state ?? null, value: answer?.output?.value ?? null, error: normErr(answer?.error)}, '')});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        handoff,
        // The tasks of the person's assistant are issues of the workspace's tracker, which this
        // page does not hold: it shows Chat. They are asked of the workspace's server as the
        // person on this device: the read of the tracker's issues and the action that files one,
        // and nothing else of Tasks.
        async tasks(given, action, argument) {
          if (!holds(given) || !issueActions.has(action)) return unknown('tasks.issues', action);
          if (!device) return noDevice();
          try {
            const targetResource = typeof argument?.issue === 'string' && argument.issue.length > 0 && action !== 'read' && action !== 'create'
              ? `tasks.issues/issues/${argument.issue}`
              : issues;
            const answer = await device.invoke({provider: ownDocument('so.tilo.tasks'), address: {resource: targetResource, action}},
              argument && Object.keys(argument).length ? argument : null);
            return JSON.stringify({ok: without({state: answer?.state ?? null, value: answer?.output?.value ?? null,
              error: answer?.error ?? null}, '')});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        actions(resource, id) {
          const from = live(id);
          if (!from) return JSON.stringify({error: {code: 'not-open', reason: 'The page is not in'}});
          try { return JSON.stringify({ok: from.actions(resource ?? undefined)}); }
          catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        async invoke(resource, action, args, confirm, id) {
          const from = live(id);
          if (!from) return JSON.stringify({error: {code: 'not-open', reason: 'The page is not in'}});
          try {
            const answer = JSON.stringify({ok: await from.invokeAction(resource, action, args ?? {}, {confirm: Boolean(confirm)}) ?? null});
            // What the app itself changed is read again without waiting for anyone's word,
            // and what comes of it is expected.
            if (action !== 'read') { expect(15000); changed(); }
            return answer;
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        async show(id, what, bringToFront, given) {
          if (!mount) return JSON.stringify({error: {code: 'not-open', reason: 'The page is not in'}});
          const native = typeof device?.openLive === 'function' && typeof globalThis.tiloOpen !== 'function';
          if (native && (!holds(given) || !what?.record || id !== 'record:' + what.app + ':' + what.record))
            return unknown('document', 'open');
          const counts = reports.get(id) ?? {mounting: 0, failed: 0, refused: 0};
          counts.mounting++; reports.set(id, counts); report(id);
          const ended = refused => {
            const now = reports.get(id);
            now.mounting = Math.max(now.mounting - 1, 0); now.failed++; if (refused) now.refused++; report(id);
          };
          try {
            if (!lives.has(id)) {
              const element = place(id);
              cancelledPending.delete(id); pendingElements.set(id, element);
              const {view, ...rest} = what;
              let made;
              const discardCancelled = async () => {
                if (pendingElements.get(id) === element) pendingElements.delete(id);
                element.remove(); try { await made?.cleanup?.(); } catch {}
                const now = reports.get(id); if (now) { now.mounting = Math.max(now.mounting - 1, 0); report(id); }
                return JSON.stringify({ok: {kept: lives.size, cancelled: true}});
              };
              try {
                const options = {...rest, instance: instance++, onStatus: status => observed(id, element, status)};
                made = native ? await device.openLive(element, options) : await beside(element, options);
                if (pendingElements.get(id) !== element || cancelledPending.delete(id)) return await discardCancelled();
                if (view) {
                  await alone(made, view);
                  if (pendingElements.get(id) !== element || cancelledPending.delete(id)) return await discardCancelled();
                }
                pendingElements.delete(id);
                lives.set(id, {element, mount: made, app: what.app, record: what.record, native});
              } catch (error) {
                if (pendingElements.get(id) === element) { pendingElements.delete(id); cancelledPending.delete(id); }
                element.remove();
                if (!lives.has(id)) { sizes.delete(id); lastFrames.delete(id); pendingFrames.delete(id); lastTitles.delete(id); }
                try { await made?.cleanup?.(); } catch {}
                throw error;
              }
            }
            const held = lives.get(id), shown = held.mount;
            if (bringToFront !== false) { front(id); shown.editor?.focus?.(); } else applyLayout();
            const status = shown.state();
            updateDocument(id, held, status);
            const now = reports.get(id); now.mounting = Math.max(now.mounting - 1, 0); report(id);
            return JSON.stringify({ok: {record: status?.record ?? null, kept: lives.size, supportsPicture: typeof shown.picture === 'function'}});
          } catch (error) {
            ended(Boolean(error?.code) || /^(unknown_action|not_permitted|not-open|gone):/.test(String(error?.message ?? '')));
            return JSON.stringify({error: failure(error)});
          }
        },
        layout(specs) {
          activeLayout.clear();
          if (Array.isArray(specs)) for (const item of specs) if (item && typeof item.id === 'string') {
            activeLayout.set(item.id, {id: item.id, x: Number(item.x) || 0, y: Number(item.y) || 0,
              width: Number(item.width) || 0, height: Number(item.height) || 0, holds: item.holds === true, visible: item.visible === true});
          }
          applyLayout();
          return true;
        },
        front(id) { front(id); return true; },
        async picture(id, maxPx) {
          const held = lives.get(id);
          if (!held?.mount || typeof held.mount.picture !== 'function') return null;
          try {
            const pic = await held.mount.picture(maxPx);
            return pic && typeof pic.pngBase64 === 'string' && pic.pngBase64
              ? JSON.stringify({width: Number(pic.width) || 0, height: Number(pic.height) || 0, pngBase64: pic.pngBase64}) : null;
          } catch { return null; }
        },
        rest() { front(null); return true; },
        // What a live thing draws now, for a check that has no eyes: its mount's own count of
        // frames, the size its content asks for and the names its semantics hold. No picture:
        // a canvas read out here gives a frame it drew before, not what is shown.
        async drawn(id) {
          const held = lives.get(id);
          if (!held) return JSON.stringify({error: {code: 'not-open', reason: 'No such live thing is mounted'}});
          try {
            try { held.mount.requestSemantics?.(); } catch { /* not offered */ }
            await new Promise(done => setTimeout(done, 400));
            const state = held.mount.state?.() ?? {};
            const words = [];
            const node = n => { if (!n) return; if (n.name) words.push(String(n.name)); if (n.value) words.push(String(n.value)); (n.children || []).forEach(node); };
            const walk = n => { if (!n) return; if (n.semantics) node(n.semantics); (n.children || []).forEach(walk); };
            walk(state.semantics?.root);
            const canvas = held.element.querySelector('canvas');
            return JSON.stringify({ok: {phase: state.phase ?? null, frames: state.frames ?? null, size: state.logicalSize ?? null,
              content: state.content ?? null, words, canvas: canvas ? [canvas.width, canvas.height] : null}});
          } catch (error) { return JSON.stringify({error: failure(error)}); }
        },
        async close(id) {
          const gone = lives.get(id), pending = pendingElements.get(id);
          if (!gone && !pending) return false;
          if (pending) { cancelledPending.add(id); pendingElements.delete(id); pending.remove(); }
          if (gone) lives.delete(id);
          for (const m of [activeLayout, holdingNow, sizes, lastFrames, pendingFrames, lastTitles]) m.delete(id);
          report(id);
          if (gone) { gone.element.remove(); try { await gone.mount.cleanup?.(); } catch {} }
          return true;
        },
      })});
    })();
    """#
}
