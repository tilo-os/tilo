#if os(macOS)
import AssistantClosed
import AssistantCore
@testable import AssistantTilo
import ShellCore
@testable import TiloLive
import WebKit
import XCTest

/// The assistant's source on Tilo against a page that speaks as Chat's does, and a host that
/// answers the person's own providers. No window is opened, nothing is fetched, nothing kept.
@MainActor
final class TiloSourceTests: XCTestCase {
    private static let site = "https://tilo.test"
    private static let ada = String(repeating: "ad", count: 32)
    private var source: TiloSource!
    private var defaults: UserDefaults!
    private var suite = ""
    private var asked: [URL] = []
    private var sessions: [Session] = []
    private var changes: [ConversationChange] = []
    private var setups: [Setup] = []
    private var sinces: [SinceLeft?] = []
    private var supervisions: [Supervision] = []
    private var listening: [Task<Void, Never>] = []

    private func start(_ mainChat: TiloSource.MainChat = .conversation(id: "c_chat", name: "chat"), livesInOwn: Bool = false,
                       closedKeys: (any ClosedKeyStore)? = nil) async throws {
        suite = "so.tilo.assistant.tests.\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
        let engine = TiloEngine(settings: try ShellSettings(site: Self.site), store: .keepsNothing)
        engine.loads = { [weak self] in self?.asked.append($0) }
        source = TiloSource(engine: engine, mainChat: mainChat, livesInOwn: livesInOwn, defaults: defaults, closedKeys: closedKeys)
        let source = source!
        listening = [
            Task { for await session in source.session() { self.sessions.append(session) } },
            Task { for await change in source.conversation(.main) { self.changes.append(change) } },
            Task { for await setup in source.setup() { self.setups.append(setup) } },
        ]
        engine.view.loadHTMLString(Self.page, baseURL: URL(string: "\(Self.site)/app/"))
        try await until("the page is there") {
            (try? await engine.view.callAsyncJavaScript("return typeof window.enter", arguments: [:], in: nil, contentWorld: .page)) as? String == "function"
        }
    }

    override func tearDown() async throws {
        for task in listening { task.cancel() }
        UserDefaults.standard.removePersistentDomain(forName: suite)
        source = nil
    }

    /// As Tilo's one-app page of Chat: its mount lists and reads Chat's messages, takes Chat's
    /// send and the answer to a question, and names the person's row. With `enter(true)` it
    /// hands a native host its device's entry, behind which a host keeps a vault, the person's
    /// models and their events.
    static let page = #"""
    <!doctype html><html data-arrival="load"><title>Tilo</title><span id="status"></span><div id="semantics"></div>
    <script>
      const root = document.documentElement;
      const ADA = 'ad'.repeat(32);
      // As a page that names a member by its kind spells the conversation of Ada and her assistant.
      const DIRECT = 'direct:[{"person":"' + ADA + '"},{"agent":"assistant"}]';
      const hex = text => [...text].map(letter => letter.charCodeAt(0).toString(16).padStart(2, '0')).join('');
      window.messages = [];
      window.heard = [];
      window.hostAsked = [];
      window.vault = [];
      window.assignments = [];
      window.learned = [{id: 'f1', text: 'Prefers short replies', source: 'said in the main chat', at: 1794900100000, by: 'assistant'},
        {id: 'f2', text: 'Answers mail in the morning', source: 'said in the main chat', at: 1794900200000, by: 'assistant'}];
      window.learnedCalls = [];
      window.events = [{id: 'e-1', name: 'Morning rundown', sort: 'scheduled', when: 'every day at 07:30', nextAtMs: 1794990600000,
        instruction: 'Tell me what matters today', on: true, permits: []},
        {id: 'e-2', name: 'When a mail comes in', sort: 'event', when: 'when "so.tilo.mail" sends "arrival"', onlyIf: 'The sender is new',
        every: 3, instruction: 'Draft a reply', on: false, permits: [{action: 'send'}]}];
      const said = value => ({state: 'completed', output: {value}});
      const touch = () => { document.getElementById('semantics').textContent = String(Math.random()); };
      window.post = message => { window.messages.push({ts: 1794900000 + window.messages.length, question: null, share: null, attachments: [], ...message}); touch(); };
      const refuse = (resource, action) => { throw new Error(`unknown_action: no action addressed by (${resource}, ${action})`); };
      const providers = () => ({providers: [{id: 'anthropic', name: 'Anthropic', protocol: 'anthropic', endpoint: 'https://api.anthropic.com',
        configured: true, models: [{id: 'm-1', label: 'Model one'}, {id: 'm-2', label: 'Model two'}], defaultModel: 'm-1'},
        {id: 'openai', name: 'OpenAI', protocol: 'openai', endpoint: 'https://api.openai.com', configured: false, models: [{id: 'o-1', label: 'Other'}]}],
        defaultProvider: 'anthropic', assignments: window.assignments});
      // A person who linked no provider yet (`window.unlinked`): what they add stands here.
      window.added = [];
      window.keys = [];
      // What her server told her (`so.tilo.assistant/assistant.told`), and what a device said she saw. An
      // ask that waits is held until the log moves, for `window.holds` milliseconds at most.
      window.told = [];
      window.acknowledged = [];
      // What a device handed her server to be reached while its app is closed, and how often one took that back.
      window.registered = [];
      window.unregistered = 0;
      // A message in her conversation with the assistant.
      window.direct = message => window.post({channel: DIRECT, ...message});
      window.tell = thing => { window.told = window.told.filter(one => one.id !== thing.id).concat([thing]); window.logMoved?.(); };
      const own = () => window.unlinked ? {providers: window.added, defaultProvider: null, assignments: window.assignments} : providers();
      // An agent as the workspace keeps one. `window.agents` is what its server keeps and offers
      // a person's device; a server that has none of it offers no such read.
      window.kept = (id, more = {}) => ({id, name: id, keeper: {person: ADA}, model: null, mcp_client: null, sub: null,
        state: {$variant: 'active'}, created_at: 1794900000000, ...more});
      // Chat's own document of the workspace, as its server names what it offers of one, and
      // what a person's device asked of the server: `chat read`, `tilo.models list`.
      const CHAT = 'record:so.tilo.chat:';
      window.asks = [];
      const noAgents = () => { throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'}); };
      // As the page that asks before it pairs: its card, its sentences, its two buttons.
      window.askWhose = (whose, server) => {
        const card = document.createElement('div'); card.className = 'tilo-entry-card tilo-pair'; card.dataset.card = 'pair-whose';
        const heading = document.createElement('h2'); heading.textContent = 'Add this device?';
        const line = text => { const said = document.createElement('p'); said.textContent = text; return said; };
        const go = document.createElement('button'); go.className = 'tilo-entry-primary'; go.textContent = 'Add this device';
        const stop = document.createElement('button'); stop.textContent = 'Stop';
        go.addEventListener('click', () => { card.remove(); window.agreed = true; });
        stop.addEventListener('click', () => { card.remove(); window.agreed = false; });
        card.append(heading, line(whose), line(server), go, stop);
        document.body.append(card);
      };
      const device = Object.freeze({
        person: ADA, workspace: 'ws-1',
        catalogue: async () => ({actions: []}), status: async invocation => ({invocation, state: 'succeeded'}),
        ownWorkspace: async () => {
          if (window.noOwn) throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
          return {id: 'own-7', name: 'Mine', origin: 'https://host.example:8443'};
        },
        invoke: async (target, argument) => {
          const key = target.provider === 'so.tilo.assistant' || target.provider === 'tilo.activity'
            ? target.provider + '/' + target.address.resource + ' ' + target.address.action
            : target.provider + ' ' + target.address.action;
          window.hostAsked.push(key);
          window.asks.push(key.replace(CHAT, 'chat'));
          const done = value => ({invocation: 'i', state: 'succeeded', output: {value, resources: []}});
          switch (key) {
            case 'tilo.vault add':
              window.vault.push({...argument});
              return done({reference: 'vault.item:0a', kind: argument.kind, belongsTo: argument.belongsTo, addedAt: 1794900000});
            case 'tilo.vault list':
              return done({items: window.vault.map((item, at) => ({reference: 'vault.item:0' + at, kind: item.kind, belongsTo: item.belongsTo, addedAt: 1794900000}))});
            case 'tilo.models list': return done(own());
            case 'so.tilo.assistant/assistant.asking list':
              if (window.agentPermissions) return done({permissions: window.agentPermissions});
              return noAgents();
            case 'so.tilo.assistant/assistant.told list': {
              // A server that tells nothing this way (`window.told = null`) does not know the ask.
              if (!window.told) throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
              const newer = () => window.told.filter(one => one.seq > (argument?.after ?? 0));
              if (!newer().length && argument?.waitMs) {
                await new Promise(moved => { window.logMoved = moved; setTimeout(moved, Math.min(argument.waitMs, window.holds ?? 150)); });
              }
              return done({told: newer(), newest: Math.max(0, ...window.told.map(one => one.seq))});
            }
            case 'so.tilo.assistant/assistant.told acknowledge': {
              window.acknowledged.push(argument);
              const seen = window.told.find(one => one.id === argument.told);
              if (seen) window.tell({...seen, seq: Math.max(...window.told.map(one => one.seq)) + 1, acknowledged: {atMs: 1794900300000, device: argument.device ?? '', by: argument.by}});
              return done(null);
            }
            // What she was told while she was away, where she was (`window.since`).
            case 'tilo.activity/workspace.activity summary':
              if (window.sinceFailCount > 0) {
                window.sinceFailCount -= 1;
                throw Object.assign(new Error('temporarily unavailable'), {code: 'action_failed'});
              }
              return done(window.since ?? {workspace: 'ws-1', away: false});
            case 'so.tilo.assistant/assistant.push-addresses register': window.registered.push(argument); return done({addresses: []});
            case 'so.tilo.assistant/assistant.push-addresses unregister': window.unregistered += 1; return done({addresses: []});
            case 'tilo.models add-preset': {
              const made = {id: argument.preset, name: argument.preset === 'anthropic' ? 'Anthropic' : argument.preset, protocol: argument.preset,
                endpoint: 'https://api.' + argument.preset + '.example', configured: false, models: []};
              window.added.push(made);
              return done(made);
            }
            case 'tilo.models set-key': {
              window.keys.push(argument.key);
              const keyed = window.added.find(one => one.id === argument.provider);
              keyed.configured = true;
              return done(keyed);
            }
            case 'tilo.models refresh-models': {
              const listed = window.added.find(one => one.id === argument.provider);
              listed.models = [{id: 'm-1', label: 'Model one'}, {id: 'm-2', label: 'Model two'}];
              return done({provider: listed});
            }
            case CHAT + ' read': {
              // A server whose answer never comes (`window.hangs`).
              if (window.hangs) return new Promise(() => {});
              if (!window.agents) noAgents();
              const one = target.address.resource.split('/')[2];
              // A server that lists the agents and lets nobody read one of them (`window.rowsOnly`).
              if (one && window.rowsOnly) noAgents();
              // A server that says each agent whole in its list and offers no read of one agent
              // (`window.wholeRows`): what main's server answered on 17 November 2026.
              if (!one && window.hideFirst) { window.hideFirst = false; return done({agents: []}); }
              const listed = !one && window.hides > 0 ? (window.hides -= 1, window.agents.filter(agent => !agent.fresh)) : window.agents;
              if (window.wholeRows) { if (one) noAgents(); return done({agents: listed}); }
              if (one) return done(window.agents.find(agent => agent.id === one) ?? null);
              return done({kind: 'chat.agent', agents: listed.map(agent => ({item: 'chat.agent/agents/' + agent.id, name: agent.name}))});
            }
            case CHAT + ' create-agent':
              if (!window.agents) noAgents();
              if (window.mayNotMake) throw Object.assign(new Error('Your role in this workspace may not make an agent'), {code: 'not_permitted'});
              window.madeWith = argument;
              // Another device of hers made its own in the same moment (`window.twin`: what it is kept with).
              if (window.twin) window.agents.push(window.kept('twin', {name: argument.name, ...window.twin}));
              window.agents.push(window.kept(argument.name.toLowerCase(), {name: argument.name, created_at: 1794900009000 + window.agents.length,
                ...(window.wholeRows ? {keeper: ADA, state: 'active'} : {})}));
              // A server that lists it only some reads later (`window.late`: how many reads).
              if (window.late) { window.agents.at(-1).fresh = true; window.hides = window.late; }
              if (window.loseReceipt) return {state: 'accepted'};
              return done({agent: window.agents.at(-1).id});
            case CHAT + ' retire-agent':
              window.agents.find(agent => agent.id === argument.agent).state = {$variant: 'retired'};
              return done(null);
            case CHAT + ' set-agent-on-host':
              // What was asked is kept on the agent as it was said: which agent, and the flag.
              Object.assign(window.agents.find(agent => agent.id === argument.agent), argument);
              // A busy server: it took the ask and says so, and is not done (`window.unanswered`: how often).
              if (window.unanswered > 0) { window.unanswered -= 1; return {invocation: 'i', state: 'accepted'}; }
              return done(null);
            case 'tilo.models set-assignments':
              for (const kind of argument.kinds) {
                window.assignments = window.assignments.filter(row => row.kind !== kind);
                if (argument.model) window.assignments.push({kind, provider: argument.provider, model: argument.model});
              }
              return done(own());
            case 'so.tilo.assistant/assistant.importance read':
              return done({lines: [{id: 'l1', words: 'Anything from the people I work for', by: 'person', atMs: 1794900000000},
                {id: 'l2', words: 'Nothing about newsletters', onlyWhile: {fact: 'travelling', is: 'no'}, by: 'person', atMs: 1794900000001}],
                facts: [{name: 'travelling', value: 'no', by: 'person', atMs: 1794900000002}], throughQuiet: [], keptOnHost: [], revision: 3});
            case 'so.tilo.assistant/assistant.day read':
              if (!window.day) throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
              if (window.holdDayRead) {
                await new Promise(release => { window.releaseDayRead = release; });
              }
              return done(window.day);
            case 'so.tilo.assistant/assistant.day set-zone':
              if (!window.day) throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
              (window.daySetZones ??= []).push(argument);
              if (window.rejectDayZone) throw Object.assign(new Error('Unsupported time zone'), {code: 'invalid_arguments'});
              window.day = {...window.day, zone: argument.zone, zoneBy: argument.origin ?? 'person'};
              return done(window.day);
            case 'tilo.events list': return done({events: window.events});
            case 'tilo.events pause': case 'tilo.events resume':
              window.events.find(event => event.id === argument.event).on = target.address.action === 'resume';
              return done({events: window.events});
            // The person's alone: one permission of an event is taken back, and the event is answered.
            case 'tilo.events withdraw-permission': {
              const one = window.events.find(event => event.id === argument.event);
              if (!one) throw Object.assign(new Error('you keep no such event here'), {code: 'refused'});
              (window.eventCalls ??= []).push('withdraw-permission ' + argument.event + ' ' + argument.rule.action);
              one.permits = one.permits.filter(rule => rule.action !== argument.rule.action);
              return done(one);
            }
            // An event is removed for good, and the events that remain are answered.
            case 'tilo.events remove':
              if (!window.events.some(event => event.id === argument.event)) throw Object.assign(new Error('you keep no such event here'), {code: 'refused'});
              (window.eventCalls ??= []).push('remove ' + argument.event);
              window.events = window.events.filter(event => event.id !== argument.event);
              return done({events: window.events});
            case 'so.tilo.assistant/assistant.profiles list':
              if (!window.profiles) throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
              return done(window.profiles);
            case 'so.tilo.assistant/assistant.profiles switch-workspace': {
              if (!window.profiles) throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
              const target = argument.workspace;
              window.profiles = {
                ...window.profiles,
                currentWorkspace: target,
                workspaces: window.profiles.workspaces.map(w => ({...w, isCurrent: w.id === target})),
              };
              return done(window.profiles);
            }
            default: throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
          }
        },
      });
      window.enter = withDevice => {
        localStorage.setItem('tilo-host-memberships', JSON.stringify({home: {workspace: 'ws-1', userPublicKey: ADA}}));
        if (withDevice) globalThis.tiloNativeHost.device(device);
        root.dataset.arrival = 'done';
        root.dataset.entry = 'open';
        globalThis.tiloMount = {
          semantics: document.getElementById('semantics'),
          state: () => ({workspaceName: 'Ada\'s workspace'}),
          // `window.byKind` makes it the page that names members by their kind: its read
          // names a conversation and the fields it wants, and a person's row stands under
          // another address than their identity.
          actions: () => window.byKind
            ? [{address: {resource: 'chain:messages', action: 'read'}, resource_kind: 'chat.messages',
                params: [{name: 'cursor'}, {name: 'pageSize'}, {name: 'fields'}, {name: 'where'}]},
               {address: {resource: 'chat.workspace/people/' + hex(ADA), action: 'read'}, resource_kind: 'chat.workspace.people'}]
            : [{address: {resource: 'chain:messages', action: 'read'}, resource_kind: 'chat.messages'}],
          invokeAction: async (resource, action, args) => {
            window.heard.push({resource, action, args});
            const item = resource.startsWith('chat.messages/messages/') ? window.messages.find(m => m.id === resource.split('/').pop()) : null;
            if (resource === 'chain:messages' && action === 'read') {
              // A Chat that keeps a field on no message refuses a read that names it.
              const none = (args.fields ?? []).find(field => (window.noFields ?? []).includes(field));
              if (none) throw new Error('unknown_field: a message has no field ' + none);
              const wanted = args.where?.channel;
              return said({kind: 'chat.messages', messages: [...window.messages].reverse()
                .filter(m => wanted === undefined || m.channel === wanted).slice(0, args.pageSize ?? 50)
                .map(m => ({item: 'chat.messages/messages/' + m.id, name: m.text,
                  ...Object.fromEntries((args.fields ?? []).map(field => [field, m[field] ?? null]))}))});
            }
            if (item && action === 'read') return said(item);
            if (resource === 'chat.workspace/people/' + ADA && action === 'read' && !window.byKind) return said({id: ADA, name: 'Ada Lovelace'});
            if (resource === 'chat.workspace/people/' + hex(ADA) && action === 'read' && window.byKind) return said({id: {person: ADA}, name: 'Ada Lovelace'});
            if (resource === 'chat.workspace' && action === 'send') {
              const id = 's' + window.messages.length;
              const to = args.to[0];
              window.post({id, channel: to.kind === 'agent' ? DIRECT : to.id, author: window.byKind ? {person: ADA} : ADA, text: args.text});
              return said({accepted: true, message: id, conversation: to.id});
            }
            if (resource === 'chain:messages' && action === 'stop-agent') {
              const worked = window.messages.find(m => m.id === args.message);
              if (!worked?.work) throw new Error('unknown_item: no agent works on this message');
              worked.stopped = {by: ADA, at: 1794900200};
              touch();
              return said(null);
            }
            if (resource === 'chain:messages' && action === 'stop-sharing') {
              const shared = window.messages.find(m => m.id === args.message);
              if (!shared?.share) throw new Error('refused: this message shares nothing');
              shared.share = {...shared.share, open: false, ended: true};
              touch();
              return said(null);
            }
            if (resource === 'chain:messages' && action === 'answer-question') {
              const asked = window.messages.find(m => m.id === args.message);
              if (!asked?.question) throw new Error('unknown_item: no such question');
              if (asked.question.answered) throw new Error('answered: This question was answered already');
              asked.question = {...asked.question, answered: {answer: args.answer, device: '', at: 1794900100, detail: args.detail ?? null}};
              touch();
              return said(null);
            }
            if (resource === 'person:chat.learned' && action === 'read') {
              window.learnedCalls.push('read');
              return said({kind: 'chat.learned', facts: window.learned.map(fact => ({id: fact.id, value: fact}))});
            }
            if (resource === 'person:chat.learned' && action === 'forget') {
              window.learnedCalls.push('forget ' + args.fact);
              window.learned = window.learned.filter(fact => fact.id !== args.fact);
              touch();
              return said(null);
            }
            // What the page's own window of Chat publishes of the workspace's agents, where it does.
            if (window.pageAgents && resource === 'chat.agent' && action === 'read')
              return said({kind: 'chat.agent', agents: window.pageHasWholeAgents ? window.pageAgents :
                window.pageAgents.map(one => ({item: 'chat.agent/agents/' + one.id, name: one.name}))});
            if (window.pageAgents && resource.startsWith('chat.agent/agents/') && action === 'read')
              return said(window.pageAgents.find(one => one.id === resource.split('/')[2]) ?? null);
            return refuse(resource, action);
          },
        };
      };
    </script></html>
    """#

    private func run(_ script: String) async throws {
        _ = try await source.engine.view.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page)
    }

    private func page(_ script: String, _ arguments: [String: Any] = [:]) async throws -> String {
        try await source.engine.view.callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: .page) as? String ?? ""
    }

    private func until(_ what: String, _ holds: @MainActor () async -> Bool) async throws {
        for _ in 0..<240 {
            if await holds() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("waited twelve seconds for \(what)")
        throw CancellationError()
    }

    private var held: [Item] {
        var conversation = Conversation()
        for change in changes { conversation.apply(change) }
        return conversation.items
    }

    private func words(_ item: Item) -> String {
        switch item.content {
        case .message(let message): message.text
        case .question(let question): question.text
        case .secret(let request): request.text
        default: ""
        }
    }

    private func enter(device: Bool = false, _ before: String = "") async throws {
        try await run("\(before); location.hash = '#/w/ws-1/so.tilo.chat'; enter(\(device))")
        try await until("the app is signed in") { if case .signedIn = self.sessions.last { true } else { false } }
        try await until("the conversation is told") { !self.changes.isEmpty }
    }

    func testMembersAreReadByKindOrByIdAndTheirConversationIsSpelledAsChatDoes() {
        XCTAssertEqual(ChatMember(["person": "ab"]), ChatMember(.person, id: "ab"))
        XCTAssertEqual(ChatMember(["agent": "assistant"]), ChatMember(.agent, id: "assistant"))
        XCTAssertEqual(ChatMember(["bot": "nightly"]), ChatMember(.automation, id: "nightly"))
        XCTAssertEqual(ChatMember("ab"), ChatMember(nil, id: "ab"))
        XCTAssertNil(ChatMember(["team": "x"]))
        XCTAssertNil(ChatMember(nil))
        // A person stands before an agent whatever their ids, and two of a kind by their ids.
        XCTAssertEqual(ChatConversation.direct([ChatMember(.agent, id: "assistant"), ChatMember(.person, id: "ff")]),
                       #"direct:[{"person":"ff"},{"agent":"assistant"}]"#)
        XCTAssertEqual(ChatConversation.direct([ChatMember(.person, id: "b"), ChatMember(.person, id: "a")]),
                       #"direct:[{"person":"a"},{"person":"b"}]"#)
        XCTAssertEqual(ChatConversation.direct([ChatMember(nil, id: "b"), ChatMember(nil, id: "a")]), #"direct:["a","b"]"#)
    }

    func testAReplyAtWorkCarriesWhatItsTurnDoesAsChatKeepsItWithTheReply() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        // The reply's work is what Chat gives a reader of a turn of three steps (`KeptTurn`).
        let work = try KeptTurn.work()
        try await enter("""
            window.byKind = true;
            direct({id: 'm1', author: {person: ADA}, text: 'Add the line to the letter'});
            direct({id: 'm2', author: {agent: 'assistant'}, text: '', work: \(work), stopped: null})
            """)
        try await until("the reply is held") { self.held.count == 2 }
        guard case .message(let asked) = held[0].content, case .message(let reply) = held[1].content else { return XCTFail("two messages") }
        XCTAssertNil(asked.turn, "a person's own message carries a turn")
        let turn = try XCTUnwrap(reply.turn, "the reply at work says nothing of what its turn does")
        XCTAssertEqual(turn.now, .step("Append paragraph: word-processor"))
        XCTAssertEqual(turn.steps.map(\.words),
                       ["List: word-processor", "Append paragraph: word-processor", "Append paragraph: word-processor"])
        XCTAssertEqual(turn.steps.map(\.outcome), [.done, .done, .failed])
    }

    func testOnAPageThatNamesMembersByKindTheConversationWithTheAgentFillsInOneReadAndItsAnswerIsStopped() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter("""
            window.byKind = true;
            direct({id: 'm1', author: {person: ADA}, text: 'Good morning'});
            post({id: 'm2', channel: 'c_chat', author: {person: ADA}, text: 'Said in a channel'});
            post({id: 'm3', channel: DIRECT, author: {agent: 'assistant'}, text: 'Good morning, Ada',
              work: {stream: null, state: {state: {$variant: 'doing', did: '', about: ''}, since: 1794900002}}, stopped: null})
            """)
        try await until("the conversation with the agent is held, and nothing of a channel") { self.held.count == 2 }
        guard case .signedIn(let person) = sessions.last else { return XCTFail("not signed in") }
        XCTAssertEqual(person.name, "Ada Lovelace", "her row stands under another address than her identity")
        guard case .message(let mine) = held[0].content, case .message(let theirs) = held[1].content else { return XCTFail("two messages") }
        XCTAssertEqual(mine.author, .person)
        XCTAssertEqual(theirs.author, .assistant)
        try await until("the agent is said to be at work") { self.changes.contains(.answering(true)) }
        // Each look is one read that names the conversation: no message is read by itself.
        let reads = try await page("return JSON.stringify(window.heard.filter(h => h.action === 'read' && h.resource !== 'chat.workspace/people/' + hex(ADA)).map(h => h.args?.where?.channel === DIRECT ? 'one' : h.resource))")
        XCTAssertFalse(reads.contains("chat.messages/messages/"), reads)
        XCTAssertTrue(reads.contains("one"), reads)

        try await source.send(Draft(text: "And now?"), to: .main)
        let sent = try await page("return JSON.stringify(window.heard.filter(h => h.action === 'send').map(h => h.args.to[0]))")
        XCTAssertEqual(JSON(text: sent), [["kind": "agent", "id": "assistant", "name": "Assistant"]])
        try await until("what was sent stands in the conversation as hers") { self.held.count == 3 }

        try await source.stopAnswering(in: .main)
        let stopped = try await page("return JSON.stringify(window.heard.filter(h => h.action === 'stop-agent').map(h => h.args.message))")
        XCTAssertEqual(stopped, #"["m3"]"#)
        try await until("the agent is said to have stopped") { self.changes.last(where: { if case .answering = $0 { true } else { false } }) == .answering(false) }
        // With nothing at work, stopping asks nothing.
        try await source.stopAnswering(in: .main)
        let again = try await page("return String(window.heard.filter(h => h.action === 'stop-agent').length)")
        XCTAssertEqual(again, "1")
    }

    /// A share stands in its message as a live thing. It is the person's to end only where the
    /// message says an agent made it for them and for nobody else: not what was made for someone
    /// else, for two, for nobody, what says nothing, or their own. Ending it is Chat's own
    /// `stop-sharing` on that message and no other, and the ended share's place is gone.
    func testAShareTheirAssistantMadeForThemIsTheirsToEndWithChatsOwnStopSharing() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter("""
            window.byKind = true;
            const BO = 'b0'.repeat(32);
            const poem = [{at: {app: 'so.tilo.word-processor', reference: {label: 'A poem'}}}];
            const share = {access: 'edit', open: true, ended: false};
            const made = people => ({by: {member: {agent: 'assistant'}}, for: people.map(person => ({by: {member: {person}}}))});
            const shared = (id, more) => direct({id, author: {agent: 'assistant'}, text: id, share: {...share}, attachments: poem, ...more});
            shared('s1', {acting: made([ADA])});
            shared('s2', {acting: made([BO])});
            shared('s3', {acting: made([ADA, BO])});
            shared('s4', {acting: made([])});
            shared('s5', {});
            shared('s6', {author: {person: ADA}, acting: {by: {member: {person: ADA}}}});
            shared('s7', {acting: {by: {member: {bot: 'bridge'}}, for: [made([ADA])]}})
            """)
        try await until("the seven shares are held") { self.held.count == 7 }
        let things = held.compactMap { item -> AssistantCore.LiveThing? in
            if case .message(let message) = item.content { message.live.first } else { nil }
        }
        XCTAssertEqual(things.map(\.title), Array(repeating: "A poem", count: 7))
        XCTAssertTrue(things.allSatisfy { $0.reference.hasSuffix(":so.tilo.word-processor:@tilo:package-primary") }, "\(things.map(\.reference))")
        // The first, and the one an automation posted through her agent for her alone: the one
        // person down the chain of who acted for whom, as Chat reads it.
        XCTAssertEqual(things.map(\.theirsToEnd), [true, false, false, false, false, false, true])

        try await source.stopSharing(things[0].id)
        let stopped = try await page("return JSON.stringify(window.heard.filter(h => h.action === 'stop-sharing').map(h => [h.resource, h.args.message]))")
        XCTAssertEqual(stopped, #"[["chain:messages","s1"]]"#)
        try await until("the ended share's place is gone and its message stays") {
            guard self.held.count == 7, case .message(let ended) = self.held[0].content else { return false }
            return ended.live.isEmpty && ended.text == "s1"
        }
        guard case .message(let other) = held[6].content else { return XCTFail("the last message") }
        XCTAssertEqual(other.live.map(\.theirsToEnd), [true], "no other share was ended")
    }

    /// A page whose Chat keeps on no message whom its author acted for refuses a read that
    /// names the field. The conversation fills all the same, the field is asked for once and
    /// from then on not, and nothing there is offered to be ended.
    func testOnAPageWhoseChatKeepsNoActingTheConversationFillsAndNothingIsOfferedToEnd() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter("""
            window.byKind = true;
            window.noFields = ['acting'];
            direct({id: 's1', author: {agent: 'assistant'}, text: 'The poem', share: {access: 'edit', open: true, ended: false},
              attachments: [{at: {app: 'so.tilo.word-processor'}}],
              acting: {by: {member: {agent: 'assistant'}}, for: [{by: {member: {person: ADA}}}]}})
            """)
        try await until("the conversation is held") { self.held.count == 1 }
        guard case .message(let shared) = held[0].content else { return XCTFail("a message") }
        XCTAssertEqual(shared.live.map(\.title), ["The poem"])
        XCTAssertEqual(shared.live.map(\.theirsToEnd), [false])
        _ = try await page("direct({id: 'm2', author: {person: ADA}, text: 'Thank you'}); return ''")
        try await until("what follows is held") { self.held.count == 2 }
        let named = try await page("return JSON.stringify(window.heard.filter(h => h.action === 'read' && Object.values(h.args?.where ?? {}).includes(DIRECT)).map(h => (h.args.fields ?? []).includes('acting')))")
        let reads = (JSON(text: named)?.array ?? []).map { $0.bool ?? false }
        XCTAssertEqual(reads.first, true, "the first read names the field: \(named)")
        XCTAssertEqual(reads.last, false, "the reads after its refusal do not: \(named)")
        XCTAssertEqual(reads.filter { $0 }.count, 1, "it is named once: \(named)")
    }

    func testTheAppIsSignedInAsThePersonAndItsConversationFillsAndFollows() async throws {
        try await start()
        // An app nobody paired says so, before anything else.
        try await until("the app says where it stands") { !self.sessions.isEmpty }
        XCTAssertEqual(sessions.first, .signedOut)
        try await enter("""
            post({id: 'm1', channel: 'c_chat', author: ADA, text: 'Good morning'});
            post({id: 'm2', channel: 'c_elsewhere', author: 'agent-1', text: 'Not of this conversation'});
            post({id: 'm3', channel: 'c_chat', author: 'agent-1', text: 'Good morning, Ada'})
            """)
        XCTAssertEqual(sessions.last, .signedIn(Person(id: .init(Self.ada), name: "Ada Lovelace", workspace: "Ada's workspace", workspaceID: "ws-1")))
        // What the conversation held, oldest first, and only its own pieces.
        guard case .all(let first) = changes.first else { return XCTFail("the first change is not the whole conversation") }
        XCTAssertEqual(first.map(words), ["Good morning", "Good morning, Ada"])
        XCTAssertEqual(first.map(\.id.value), ["chat.messages/messages/m1", "chat.messages/messages/m3"])
        guard case .message(let mine) = first[0].content, case .message(let theirs) = first[1].content else { return XCTFail("no messages") }
        XCTAssertEqual(mine.author, .person)
        XCTAssertEqual(theirs.author, .assistant)
        // A message posted elsewhere arrives at the page's word, as an addition. This one carries a view.
        try await run("post({id: 'm4', channel: 'c_chat', author: 'agent-1', text: 'One more thing', view: {source: 'view areas() { for a in tasks.tracker.areas { text(a.name) } }', reads: ['tasks'], version: 1, at: 5, earlier: []}})")
        try await until("the new piece is told") { self.held.count == 3 }
        guard case .added(let added) = changes.last else { return XCTFail("a new piece was not told as added") }
        XCTAssertEqual(added.map(words), ["One more thing"])
        // The view stands in its message as a live thing named by the message and its conversation,
        // sized by what Tilo's page says of it. The view's text is nowhere in what the app keeps of it.
        guard case .message(let carrying) = added.first?.content else { return XCTFail("the new piece is no message") }
        XCTAssertEqual(carrying.live.map(\.reference), ["view:m4:c_chat"])
        XCTAssertEqual(carrying.live.map(\.title), ["Tasks"])
        XCTAssertEqual(carrying.live.map(\.sizesItself), [true])
        XCTAssertEqual(carrying.live.first?.reference.contains("tracker"), false)
        XCTAssertTrue(mine.live.isEmpty)
        // The app keeps where it was paired into, to come back as itself.
        XCTAssertEqual(defaults.string(forKey: "TiloLiveRoute"), "/w/ws-1")
    }

    func testSeparateAssistantChatsSendOnlyToTheThreadReturnedByTheWorkspace() async throws {
        try await start()
        try await enter("window.byKind = true")
        try await run("""
        const published = tiloMount.actions, invoke = tiloMount.invokeAction;
        const root = 'tl:so.tilo.assistant:assistant';
        const ref = {app:'so.tilo.chat', kind:'tl.so.tilo.chat.Thread', id:'inbox/own/t1', label:''};
        tiloMount.actions = () => [...published(), ...['new_chat','ask_in_thread'].map(action => ({
            resource_kind:'tl.so.tilo.assistant.Assistant', address:{resource:root,action}
        }))];
        tiloMount.invokeAction = async (resource, action, args) => {
            if (resource !== root) return invoke(resource, action, args);
            if (action === 'new_chat') return {state:'completed',output:{value:ref}};
            if (action !== 'ask_in_thread' || args.thread.id !== ref.id || args.thread.kind !== ref.kind)
                throw new Error('not a chat of this assistant');
            post({id:'m-thread-' + window.messages.length,channel:ref.id,author:{person:ADA},text:args.body});
            return {state:'completed',output:{value:null}};
        };
        """)
        let thread = try await source.newChat(title: "Renewals")
        XCTAssertEqual(thread.title, "Renewals")
        let chat = Chat.thread(thread.id)
        var received = Conversation()
        listening.append(Task { for await change in source.conversation(chat) { received.apply(change) } })
        try await source.send(Draft(text: "Summarize renewals"), to: chat)
        try await until("the message is in its own thread") { received.items.first?.message?.text == "Summarize renewals" }
        XCTAssertEqual(received.items.count, 1)
        var context = Draft(text: "", windowContext: [
            .init(application: "Notes", title: "Renewals", outline: "Expires in March", primary: true),
        ])
        context.liveTopic = .init(id: "renewals", title: "Plan", chat: chat, reference: "record:so.tilo.writer:plan")
        try await source.send(context, to: chat)
        try await until("the thread receives the reviewed text without a file") { received.items.count == 2 }
        let message = try XCTUnwrap(received.items.last?.message)
        XCTAssertEqual(message.text, "")
        XCTAssertTrue(message.attachments.isEmpty)
        XCTAssertEqual(message.windowReference,
                       "Tilo live view · Plan\nrecord:so.tilo.writer:plan\n\nNotes — Renewals (text only)\nExpires in March")
        // This older page has no structured reply action. The answer still
        // belongs to the thread and the fallback must keep its own disclosure.
        context.answers = Answered(try XCTUnwrap(received.items.first?.id), words: "Summarize renewals")
        context.liveTopic = nil
        try await source.send(context, to: chat)
        try await until("the fallback reply stays in the thread") { received.items.count == 3 }
        XCTAssertEqual(received.items.last?.message?.text, "> Summarize renewals")
        XCTAssertEqual(received.items.last?.message?.windowReference, "Notes — Renewals (text only)\nExpires in March")
        XCTAssertTrue(held.isEmpty)
        do {
            try await source.send(Draft(text: "private"), to: .thread("unknown"))
            XCTFail("An unknown thread received a message")
        } catch SourceProblem.refused { }
        let channels = try await page("return JSON.stringify(messages.map(m => m.channel))")
        XCTAssertEqual(channels, "[\"inbox/own/t1\",\"inbox/own/t1\",\"inbox/own/t1\"]")
    }

    func testRecentsReadOnlyActiveThreadsOfThisAssistantAndRestoreTheirContents() async throws {
        try await start()
        try await enter("window.byKind = true")
        try await run("""
        const published = tiloMount.actions, invoke = tiloMount.invokeAction;
        const read = (ty, id) => ({resource_kind:'tl.so.tilo.chat.' + ty,
            address:{resource:'tl:so.tilo.chat:' + id, action:'read'}});
        tiloMount.actions = () => [...published(), read('Direct','other'), read('Direct','c_chat'),
            read('Thread','inbox/hidden'), read('Thread','inbox/archive'), read('Thread','inbox/own')];
        tiloMount.invokeAction = async (resource, action, args) => {
            const answer = value => ({state:'completed',output:{value}});
            if (resource === 'tl:so.tilo.chat:other') { window.otherWasRead = true; return answer({threads:[]}); }
            if (resource === 'tl:so.tilo.chat:c_chat') return answer({threads:[
                {item:'tl:so.tilo.chat:inbox/archive'}, {item:'tl:so.tilo.chat:inbox/own'}
            ]});
            if (resource === 'tl:so.tilo.chat:inbox/archive') return answer({archived:true,name:'Archived'});
            if (resource === 'tl:so.tilo.chat:inbox/own') return answer({archived:false,name:'Renewals'});
            return invoke(resource, action, args);
        };
        post({id:'m-previous',channel:'inbox/own',author:{person:ADA},text:'Previous question'});
        """)
        await source.readThreads()
        var topics = source.threads().makeAsyncIterator()
        let visible = await topics.next()
        XCTAssertEqual(visible, [AssistantThread(id: "inbox/own", title: "Renewals")])
        guard visible?.first?.id == "inbox/own" else { return }
        var restored = source.conversation(.thread("inbox/own")).makeAsyncIterator()
        guard case .all(let previous) = await restored.next() else { return XCTFail("No conversation") }
        XCTAssertEqual(previous.first?.message?.text, "Previous question")
        let unrelated = try await page("return String(Boolean(window.otherWasRead))")
        XCTAssertEqual(unrelated, "false")
    }

    func testThreadDiscoveryRejectsUnrelatedResourcesAndMismatchedRoots() {
        let create: JSON = ["resource_kind": "tl.so.tilo.assistant.Assistant",
                            "address": ["resource": "mine", "action": "byxs7gw6"]]
        let reply: JSON = ["resource_kind": "tl.so.tilo.assistant.Assistant",
                           "address": ["resource": "other", "action": "b7madbju"]]
        XCTAssertNil(ThreadActions([create, reply]))
        XCTAssertNil(ThreadActions.reference(["app": "so.tilo.chat", "kind": "tl.so.tilo.chat.Direct",
                                              "id": "main", "label": "Not a separate chat"]))
    }

    func testWhatIsTypedGoesThroughChatsOwnSendAndStandsAsThePersons() async throws {
        try await start()
        try await enter()
        try await source.send(Draft(text: "Please draft a reply"), to: .main)
        try await until("what was sent stands in the conversation") { self.held.map(self.words) == ["Please draft a reply"] }
        guard case .message(let message) = held[0].content else { return XCTFail("no message") }
        XCTAssertEqual(message.author, .person)
        let sent = try await page("return JSON.stringify(window.heard.filter(call => call.action === 'send').map(call => [call.resource, call.args.to, call.args.text, call.args.attached]))")
        XCTAssertEqual(JSON(text: sent), [["chat.workspace", [["id": "c_chat", "kind": "conversation", "name": "chat"]], "Please draft a reply", []]])
        // A file is refused with a sentence, and nothing is sent in its place.
        do {
            try await source.send(Draft(text: "With a file", files: [.init(url: URL(fileURLWithPath: "/tmp/report.pdf"))]), to: .main)
            XCTFail("a file was taken for sent")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("A file cannot be sent from this app yet"))
        }
        XCTAssertEqual(held.count, 1)
    }

    func testAQuestionThatWaitsIsAnsweredOnceWithOneOfItsAnswers() async throws {
        try await start()
        try await enter("""
            post({id: 'q1', channel: 'c_chat', author: 'agent-1', text: 'Shall I send the reply?',
                  question: {kind: 'choice', person: ADA, answers: [{id: 'send', label: 'Send it'}, {id: 'no', label: ''}], detail: '',
                             answered: null, outcome: null, withdrawn: null}})
            """)
        guard case .question(let question) = held[0].content else { return XCTFail("the question is no question") }
        XCTAssertEqual(question.text, "Shall I send the reply?")
        XCTAssertEqual(question.choices, [Choice(id: "send", title: "Send it", isMain: true), Choice(id: "no", title: "no")])
        XCTAssertTrue(question.waits)
        try await source.answer(question.id, with: "send")
        try await until("the answer stands on the question") {
            if case .question(let now)? = self.held.first?.content { now.answer == "send" } else { false }
        }
        let answered = try await page("return JSON.stringify(window.heard.filter(call => call.action === 'answer-question').map(call => [call.resource, call.args]))")
        XCTAssertEqual(JSON(text: answered), [["chain:messages", ["answer": "send", "message": "q1"]]])
        // Chat's own refusal of a second answer is said as it is.
        do {
            try await source.answer(question.id, with: "no")
            XCTFail("a question was answered twice")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("This question was answered already"))
        }
    }

    private static let secretQuestion = """
        post({id: 'k1', channel: 'c_chat', author: 'agent-1', text: 'I need the key for the reports API.',
              question: {kind: 'secret', person: ADA, answers: [{id: 'filled', label: ''}, {id: 'declined', label: ''}],
                         detail: JSON.stringify({kind: 'key', belongsTo: ['https://api.example:8443'], username: 'ada'}),
                         answered: null, outcome: null, withdrawn: null}})
        """

    func testASecretGoesToTheVaultAndTheConversationHoldsOnlyItsReference() async throws {
        try await start()
        try await enter(device: true, Self.secretQuestion)
        guard case .secret(let request) = held[0].content else { return XCTFail("the request for a secret is none") }
        XCTAssertEqual(request.name, "api.example")
        XCTAssertEqual(request.state, .waiting)
        let typed = "sk-typed-into-the-protected-field"
        try await source.keep(Secret(typed), for: request.id)
        try await until("the request says the vault has it") {
            if case .secret(let now)? = self.held.first?.content { now.state == .kept } else { false }
        }
        // The host's vault got it, with what the question said it is for.
        let kept = try await page("return JSON.stringify(window.vault)")
        XCTAssertEqual(JSON(text: kept), [["kind": "key", "belongsTo": ["https://api.example:8443"], "username": "ada",
                                           "secret": "sk-typed-into-the-protected-field"]])
        // The conversation was told the item's reference, and Chat was told nothing else:
        // what was typed stands in no message and in nothing Chat's own actions were asked.
        let told = try await page("return JSON.stringify(window.heard.filter(call => call.action === 'answer-question').map(call => call.args))")
        XCTAssertEqual(JSON(text: told), [["answer": "filled", "detail": ["reference": "vault.item:0a"], "message": "k1"]])
        let leaked = try await page("return String(JSON.stringify([window.messages, window.heard]).includes(typed)) + ' ' + String(document.documentElement.outerHTML.includes(typed))",
                                    ["typed": typed])
        XCTAssertEqual(leaked, "false false")
        XCTAssertFalse(String(describing: held).contains(typed))
        XCTAssertFalse(String(describing: changes).contains(typed))
        // Nothing of it is kept by the app beside the conversation.
        XCTAssertFalse(String(describing: defaults.dictionaryRepresentation()).contains(typed))
        // What it can sign in to is said by where it belongs, never by what it is.
        var seen = Supervision()
        let supervision = Task { for await now in self.source.supervision() { seen = now } }
        try await until("the vault's item is listed") { seen.logins.map(\.name) == ["api.example"] }
        supervision.cancel()
    }

    /// A mail account's password as its person's server asks for it: the question above, for two
    /// servers, typed and kept, and told by the server that one of them did not take it.
    private static let refusedPassword = secretQuestion
        .replacingOccurrences(of: "['https://api.example:8443']",
                              with: "['imap://imap.provider.example:993', 'smtp://smtp.provider.example:465']")
        .replacingOccurrences(of: "answered: null, outcome: null", with: """
            answered: {answer: 'filled', device: '', at: 1794900100, detail: JSON.stringify({reference: 'vault.item:0a'})}, \
            outcome: {outcome: 'failed', detail: 'That password was not accepted by imap.provider.example.'}
            """)

    func testAPasswordItsServerDidNotTakeSaysSoAndItsCardNamesBothServers() async throws {
        try await start()
        try await enter(device: true, Self.refusedPassword)
        guard case .secret(let request) = held[0].content else { return XCTFail("the request for a secret is none") }
        // Both servers the password belongs to, not the first alone.
        XCTAssertEqual(request.name, "imap.provider.example, smtp.provider.example")
        // Typed and kept is not signed in: the card says what the server said, not that the vault has it.
        XCTAssertNotEqual(request.state, .kept)
        XCTAssertEqual(request.state, .refused("That password was not accepted by imap.provider.example."))
    }

    func testNothingTypedIsKeptNowhereAndAPageWithNoWayToTheVaultLeavesTheQuestionWaiting() async throws {
        try await start()
        // Tilo's page as it was before it knew of a native host: no way to the person's vault.
        try await enter(device: false, Self.secretQuestion)
        guard case .secret(let request) = held[0].content else { return XCTFail("the request for a secret is none") }
        do {
            try await source.keep(Secret(""), for: request.id)
            XCTFail("nothing was taken for a secret")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("Nothing was typed"))
        }
        do {
            try await source.keep(Secret("typed"), for: request.id)
            XCTFail("a secret was taken where no vault is reached")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("This page hands a native app no way to its person's own providers"))
        }
        // The secret went nowhere instead: the question still waits, unanswered.
        let state = try await page("return JSON.stringify([window.vault.length, window.heard.filter(call => call.action === 'answer-question').length, JSON.stringify(window.heard).includes('typed')])")
        XCTAssertEqual(state, "[0,0,false]")
        // Declining needs no vault: it is Chat's own answer.
        try await source.decline(request.id)
        try await until("the request says it was declined") {
            if case .secret(let now)? = self.held.first?.content { now.state == .declined } else { false }
        }
    }

    func testSetupUsesTheLinkedProfileAndOnlyAnExactRequestAssignment() async throws {
        try await start()
        try await enter(device: true, """
            window.unlinked = true
            const official = {id: 'p-7', name: 'Studio', protocol: 'open-ai-compatible',
              endpoint: 'https://api.openai.com/v1', configured: true, enabled: true,
              defaultModel: 'gpt-4.1', models: [{id: 'gpt-4.1'}, {id: 'gpt-4.1-2025-04-14'},
                {id: 'gpt-4.1-mini'}, {id: 'gpt-6.2-sol', label: 'Sol'}, {id: 'gpt-6.2-sol-preview'}]}
            window.added = [official,
              {...official, id: 'openai', name: 'OpenAI', endpoint: 'https://models.example.test/v1'},
              {...official, id: 'off', enabled: false}, {...official, id: 'missing', configured: false}]
            window.assignments = [{kind: 'task', provider: 'p-7', model: 'gpt-6.2-sol'}]
            """)
        let initial = try await source.models()
        XCTAssertEqual(initial.filter(\.isSetupFallback).map(\.id), ["p-7/gpt-6.2-sol"])
        XCTAssertEqual(initial[3].name, "Sol")
        XCTAssertFalse(initial.contains(where: \.isRequestModel))
        XCTAssertFalse(initial.contains { $0.id.value.hasPrefix("missing/") })
        try await run("window.assignments.push({kind:'request', provider:'openai', model:'gpt-6.2-sol'})")
        let current = try await source.models()
        XCTAssertEqual(current.filter(\.isRequestModel).map(\.id), ["openai/gpt-6.2-sol"])
        try await run("window.assignments[1].provider = 'off'")
        let disabled = try await source.models()
        XCTAssertFalse(disabled.contains(where: \.isRequestModel))
        XCTAssertEqual(disabled.first { $0.id == "off/gpt-6.2-sol" }?.isEnabled, false)
        try await run("window.assignments[1].provider = 'p-7'; window.assignments[1].model = 'absent'")
        let stale = try await source.models()
        XCTAssertFalse(stale.contains(where: \.isRequestModel))
        let writes = try await page("return JSON.stringify(window.asks.filter(k => k.startsWith('tilo.models ') && k !== 'tilo.models list'))")
        XCTAssertEqual(writes, "[]")
        try await source.choose(initial[3].id, for: .request, .task)
        let assigned = try await page("return JSON.stringify(window.assignments)")
        XCTAssertEqual(assigned, #"[{"kind":"request","provider":"p-7","model":"gpt-6.2-sol"},{"kind":"task","provider":"p-7","model":"gpt-6.2-sol"}]"#)
    }

    func testTheModelsAreThePersonsOwnAndAChoiceGoesToTheirHost() async throws {
        try await start()
        try await enter(device: true)
        // Only the models of a provider that has its key can be chosen.
        let models = try await source.models()
        XCTAssertEqual(models, [ModelChoice(id: "anthropic/m-1", name: "Model one", provider: "Anthropic"),
                                ModelChoice(id: "anthropic/m-2", name: "Model two", provider: "Anthropic")])
        var seen = Supervision()
        let supervision = Task { for await now in self.source.supervision() { seen = now } }
        try await until("the main chat's model is the default") { seen.model == "Model one" }
        try await source.choose("anthropic/m-2", for: .request)
        try await until("the chosen model is said") { seen.model == "Model two" }
        supervision.cancel()
        let assigned = try await page("return JSON.stringify(window.assignments)")
        XCTAssertEqual(assigned, #"[{"kind":"request","provider":"anthropic","model":"m-2"}]"#)
        do {
            try await source.choose("no such thing", for: .task)
            XCTFail("something that is no model was chosen")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("This is no model of a provider you linked"))
        }
    }

    func testScheduledThingsAndEventsAreThePersonsOwnAndOneIsPaused() async throws {
        try await start()
        var listed: [Automation] = []
        let following = Task { for await now in self.source.automations() { listed = now } }
        try await enter(device: true)
        try await until("the events are listed") { listed.count == 2 }
        XCTAssertEqual(listed[0], Automation(id: "e-1", sort: .scheduled, title: "Morning rundown", summary: "every day at 07:30",
                                             next: Date(timeIntervalSince1970: 1_794_990_600), isOn: true))
        XCTAssertEqual(listed[1], Automation(id: "e-2", sort: .event, title: "When a mail comes in", summary: "Draft a reply",
                                             filter: "The sender is new", threshold: 3, actsAlone: true, isOn: false))
        try await source.setOn(false, for: "e-1")
        try await until("the pause is said") { listed.first?.isOn == false }
        try await source.setOn(true, for: "e-2")
        try await until("it goes on again") { listed.last?.isOn == true }
        following.cancel()
        let asked = try await page("return JSON.stringify(window.hostAsked.filter(what => what.startsWith('tilo.events ') && !what.endsWith(' list')))")
        XCTAssertEqual(asked, #"["tilo.events pause","tilo.events resume"]"#)
    }

    func testTheHostIsAskedWhenTheDeviceGetsInAndNotOnEveryChange() async throws {
        try await start()
        try await enter(device: true)
        try await until("the host was asked on the way in") {
            (try? await self.page("return String(window.hostAsked.length)")) == "13"
        }
        // Ten changes of Chat's records: the conversation follows, and the host is asked nothing.
        for n in 0..<10 {
            try await run("post({id: 'n\(n)', channel: 'c_chat', author: 'agent-1', text: 'Note \(n)'})")
        }
        try await until("the conversation followed") { self.held.count == 10 }
        try await Task.sleep(for: .milliseconds(300))
        let asked = try await page("return JSON.stringify(window.hostAsked)")
        // The first is what she was told so far: its log whole, read before her conversation is said,
        // so that nothing old is told again. The last four are what came while she was away, then the
        // ask her server is to hold until the log moves. This one answers it at once with nothing,
        // three times in a row, and is asked no more.
        XCTAssertEqual(asked, #"["so.tilo.assistant/assistant.told list","tilo.models list","tilo.vault list","so.tilo.assistant/assistant.importance read","so.tilo.assistant/assistant.day read","tilo.events list","tilo.connections list","so.tilo.assistant/assistant.profiles list","so.tilo.assistant/assistant.imessage status","tilo.activity/workspace.activity summary","so.tilo.assistant/assistant.told list","so.tilo.assistant/assistant.told list","so.tilo.assistant/assistant.told list"]"#)
    }

    func testWhatItLearnedAndWhatIsImportantAreThePersonsOwnOnTheirHost() async throws {
        try await start()
        var seen = Supervision()
        let supervision = Task { for await now in self.source.supervision() { seen = now } }
        try await enter(device: true)
        try await until("what it learned and what is important are listed") {
            seen.learned.count == 2 && !seen.importance.isEmpty
        }
        XCTAssertEqual(seen.learned.map(\.id.value), ["f2", "f1"])
        XCTAssertEqual(seen.learned.map(\.text), ["Answers mail in the morning", "Prefers short replies"])
        XCTAssertEqual(seen.learnedCount, 2)
        // The rule in the person's own words, and the situations it depends on.
        XCTAssertEqual(seen.importance, ["Anything from the people I work for", "Nothing about newsletters"])
        XCTAssertEqual(seen.situations, [Supervision.Situation(name: "travelling", value: "no")])
        // Taking one back invokes Chat's single `person:chat.learned` CRDT directly.
        try await source.forget(seen.learned[1].id)
        try await until("the fact is gone") {
            seen.learned.map(\.text) == ["Answers mail in the morning"] && seen.learnedCount == 1
        }
        supervision.cancel()
        let hostLearned = try await page("return JSON.stringify(window.hostAsked.filter(what => what.includes('learned')))")
        XCTAssertEqual(hostLearned, "[]")
        let forgetCalls = try await page("return JSON.stringify(window.learnedCalls.filter(what => what.startsWith('forget ')))")
        XCTAssertEqual(forgetCalls, #"["forget f1"]"#)
    }

    func testADeviceLetInElsewhereGoesToThePersonsOwnWorkspaceWhereTheAssistantLives() async throws {
        try await start(livesInOwn: true)
        try await run("location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("the person's own workspace is asked for") { !self.asked.isEmpty }
        XCTAssertEqual(asked.map(\.absoluteString), ["\(Self.site)/app/#/@host.example:8443/w/own-7/so.tilo.chat"])
        // There it stays: the page's own word of where it is, and no second move.
        try await run("location.hash = '#/@host.example:8443/w/own-7/so.tilo.chat'")
        try await until("the app is signed in") { if case .signedIn = self.sessions.last { true } else { false } }
        // She is signed in from the moment the page says whose device this is, before it went there.
        try await until("the app no longer keeps the workspace it was let in at") {
            self.defaults.string(forKey: "TiloLiveRoute") != "/w/ws-1"
        }
        XCTAssertEqual(asked.count, 1)
        XCTAssertEqual(defaults.string(forKey: "TiloLiveRoute"), "/@host.example:8443/w/own-7")
    }

    func testWhatTiloCannotDoFromHereYetIsRefusedWithASentence() async throws {
        try await start()
        try await enter()
        let refused: [(String, () async throws -> Void)] = [
            ("You have no assistant in this workspace yet", { try await self.source.addTask("Renew the passport") }),
            ("Tilo cannot pause an assistant yet", { try await self.source.setAssistantOn(false) }),
            ("No password manager is connected to Tilo yet", { try await self.source.fetchSecret(for: "k1") }),
            ("A file cannot be fetched into this app yet", { _ = try await self.source.file(of: "f1") }),
        ]
        for (sentence, call) in refused {
            do {
                try await call()
                XCTFail("something Tilo cannot do yet was taken for done: \(sentence)")
            } catch let problem as SourceProblem {
                XCTAssertEqual(problem, .refused(sentence))
            }
        }
        // This page reaches no host, so the person's models are not there, and it says so.
        do {
            _ = try await source.models()
            XCTFail("models were listed where no host is reached")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("This page hands a native app no way to its person's own providers"))
        }
    }

    // MARK: What her server told her

    /// A thing her server told her about a message, as its log holds one.
    private static func told(_ place: Int, _ kind: String, about message: String, title: String = "", important: Bool = false) -> String {
        """
        tell({seq: \(place), id: 'turn:ws-1:\(message):0', atMs: 1794900000000, kind: '\(kind)', title: '\(title)', words: 'said',
          about: {workspace: 'ws-1', app: 'so.tilo.chat', resource: 'chat.messages/messages/\(message)'},
          mark: {important: \(important), why: {code: '\(kind)'}}, reaches: true})
        """
    }

    func testTheAnswerToAReminderStandsUnderItsLineAndIsTheReminderOnceHerServerSaysSo() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        // Her reminder comes: what her server tells the assistant then, and its answer to that.
        try await run("""
            direct({id: 'm_ask_1', author: {agent: 'e-9'}, text: 'Remind me to stretch. (for the assistant)',
              cause: {kind: 'reminder', label: 'Stretch', key: 'k-1', person: {person: ADA}}});
            direct({id: 'm_reply_1', author: {agent: 'assistant'}, text: 'Time to stretch.', parent: 'm_ask_1'})
            """)
        try await until("the answer stands under the reminder's line") { self.held.last?.task?.title == "Stretch" }
        // What her server told the assistant is no piece of her conversation, and the answer is plain words so far.
        XCTAssertEqual(held.map(words), ["Time to stretch."])
        try await run(Self.told(1, "reminder", about: "m_ask_1", title: "Stretch"))
        try await until("the answer is her reminder") { self.held.last?.content == .reminder("Time to stretch.") }
        XCTAssertEqual(held.count, 1)
        XCTAssertFalse(held[0].isImportant)
        XCTAssertTrue(changes.contains { if case .changed(let item) = $0 { item.content == .reminder("Time to stretch.") } else { false } })
        // She saw it on this device: her server hears so, once.
        await source.seen(held[0].id, in: .main)
        await source.seen(held[0].id, in: .main)
        let heard = try await page("return JSON.stringify(window.acknowledged.map(one => [one.told, one.by]))")
        XCTAssertEqual(heard, #"[["turn:ws-1:m_ask_1:0","opened"]]"#)
    }

    func testABriefAndWhatHerRuleCallsImportantAreMarkedAsHerServerToldThem() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        try await run("""
            direct({id: 'm_ask_2', author: {agent: 'e-2'}, text: 'Brief me.',
              cause: {kind: 'brief', label: 'Northwind call in 15 minutes', key: 'k-2', person: {person: ADA}}});
            direct({id: 'm_reply_2', author: {agent: 'assistant'}, text: 'Northwind led your seed.', parent: 'm_ask_2'});
            direct({id: 'm_news', author: {agent: 'assistant'}, text: 'Maya asks for the October numbers.'})
            """)
        try await until("both stand in the main chat") { self.held.count == 2 }
        XCTAssertFalse(held.contains(where: \.isImportant))
        try await run(Self.told(1, "brief", about: "m_ask_2", title: "Northwind call in 15 minutes", important: true) + "; "
            + Self.told(2, "news", about: "m_news", important: true))
        try await until("the brief and the mark are there") { self.held.count == 2 && self.held.allSatisfy(\.isImportant) }
        XCTAssertEqual(held[0].content, .brief(Brief(title: "Northwind call in 15 minutes", text: "Northwind led your seed.")))
        XCTAssertNil(held[0].task, "a brief carries its own line")
        XCTAssertEqual(words(held[1]), "Maya asks for the October numbers.")
    }

    func testWhatFollowsAnAnsweredQuestionStandsUnderItAndCarriesNoLine() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        // She asks. Her assistant asks her before it acts, and its reply ends there. She allows it: what her
        // server then tells the assistant is no piece of her conversation, and the assistant's next words are
        // its answer to that.
        _ = try await page("""
            direct({id: 'm_1', author: {person: ADA}, text: 'Send the numbers to Maya.'});
            direct({id: 'm_r1', author: {agent: 'assistant'}, text: 'I asked you below.', parent: 'm_1'});
            direct({id: 'm_q', author: {agent: 'assistant'}, text: 'I need your answer before I do this: Send (Mail).',
              question: {kind: 'choice', person: ADA, answers: [{id: 'allow', label: ''}, {id: 'deny', label: ''}], detail: '',
                         answered: {answer: 'allow'}, outcome: null, withdrawn: null}});
            direct({id: 'm_ask_q', author: {agent: 'question'}, text: 'Your person allowed it. (for the assistant)',
              cause: {kind: 'news', label: 'I need your answer before I do this: Send (Mail).', key: 'question:m_q', person: {person: ADA}}});
            direct({id: 'm_r2', author: {agent: 'assistant'}, text: 'It is sent.', parent: 'm_ask_q'})
            """)
        try await until("what follows the answer is held") { self.held.last.map(self.words) == "It is sent." }
        // In the order things happened: her words, the reply that ended where it asked, the question, what followed.
        XCTAssertEqual(held.map(words), ["Send the numbers to Maya.", "I asked you below.",
                                         "I need your answer before I do this: Send (Mail).", "It is sent."])
        // A task line names a task. The question's own sentence is none, and nothing is watched here.
        XCTAssertNil(held.last?.task, "what follows an answered question carries no line made of the question's sentence")
        XCTAssertTrue(held.allSatisfy { $0.task == nil })
    }

    func testALogThatMovesOnceWithNothingForThisDeviceDoesNotEndTheFollowing() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        // Her server's log moves for something this device is not told: the ask it held comes back at once, with nothing.
        try await until("the ask is held") { (try? await self.page("return String(typeof window.logMoved)")) == "function" }
        _ = try await page("window.logMoved(); window.logMoved = undefined")
        try await until("it is asked again, and held") { (try? await self.page("return String(typeof window.logMoved)")) == "function" }
        // What she is told after that still reaches the app.
        _ = try await page("""
            direct({id: 'm_ask_6', author: {agent: 'e-6'}, text: 'Remind me to stretch. (for the assistant)',
              cause: {kind: 'reminder', label: 'Stretch', key: 'k-6', person: {person: ADA}}});
            direct({id: 'm_reply_6', author: {agent: 'assistant'}, text: 'Time to stretch.', parent: 'm_ask_6'})
            """)
        _ = try await page(Self.told(1, "reminder", about: "m_ask_6", title: "Stretch"))
        try await until("the answer is her reminder") { self.held.last?.content == .reminder("Time to stretch.") }
    }

    func testAServerThatTellsNothingThisWayIsAskedOnceAndTheConversationStandsAsItIs() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.told = null")
        try await run("direct({id: 'm_1', author: {agent: 'assistant'}, text: 'Good morning.'})")
        try await until("the message stands") { self.held.map(self.words) == ["Good morning."] }
        try await run("direct({id: 'm_2', author: {agent: 'assistant'}, text: 'Nine mails sorted.'})")
        try await until("the next one stands") { self.held.count == 2 }
        let asked = try await page("return String(window.asks.filter(what => what === 'so.tilo.assistant/assistant.told list').length)")
        XCTAssertEqual(asked, "1")
    }

    /// A question of the assistant's in her conversation with it, as Chat keeps one that waits.
    private static func asks(_ id: String, _ text: String, _ answers: [String]) -> String {
        """
        direct({id: '\(id)', author: {agent: 'assistant'}, text: '\(text)',
          question: {kind: 'choice', person: ADA, answers: [\(answers.map { "{id: '\($0)', label: ''}" }.joined(separator: ", "))], detail: '',
                     answered: null, outcome: null, withdrawn: null}})
        """
    }

    func testWhatHerServerKeptFromNotifyingSaysWhyAndWhatInsistsIsRaisedAgainUntilSheSawIt() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        _ = try await page("""
            direct({id: 'm_ask_3', author: {agent: 'e-3'}, text: 'Sort the mail. (for the assistant)',
              cause: {kind: 'event', label: 'Sort the mail', key: 'k-3', person: {person: ADA}}});
            direct({id: 'm_reply_3', author: {agent: 'assistant'}, text: 'Nine mails sorted.', parent: 'm_ask_3'});
            direct({id: 'm_ask_4', author: {agent: 'e-4'}, text: 'Remind me to call. (for the assistant)',
              cause: {kind: 'reminder', label: 'Call', key: 'k-4', person: {person: ADA}}});
            direct({id: 'm_reply_4', author: {agent: 'assistant'}, text: 'Call now.', parent: 'm_ask_4'})
            """)
        try await until("both answers stand") { self.held.count == 2 }
        XCTAssertNil(held[0].keptQuiet)
        // Her server tells the first as news that does not reach her, and gives its reason.
        _ = try await page("""
            tell({seq: 1, id: 'turn:ws-1:m_ask_3:0', atMs: 1794900000000, kind: 'news', title: 'Sort the mail', words: 'Nine mails sorted.',
              about: {workspace: 'ws-1', app: 'so.tilo.chat', resource: 'chat.messages/messages/m_ask_3'},
              mark: {important: false, why: {code: 'nothing-holds', fact: 'travelling', value: 'no'}}, reaches: false, actions: []})
            """)
        try await until("the piece says why it did not notify") { self.held.first?.keptQuiet != nil }
        XCTAssertEqual(held[0].keptQuiet, "Sort the mail did not notify you: not important while travelling is no.")
        XCTAssertEqual(NoticePlan.notice(for: held[0], in: .main)?.kind, .quiet)
        XCTAssertEqual(words(held[0]), "Nine mails sorted.", "its words in the conversation stay as they were")

        // The reminder insists: each time her server raises it again, the piece counts it.
        func raised(_ place: Int, _ count: Int) -> String {
            """
            tell({seq: \(place), id: 'turn:ws-1:m_ask_4:0', atMs: 1794900000000, kind: 'reminder', title: 'Call', words: 'Call now.',
              about: {workspace: 'ws-1', app: 'so.tilo.chat', resource: 'chat.messages/messages/m_ask_4'},
              mark: {important: false, why: {code: 'reminder'}}, reaches: true, actions: [],
              insists: {everySecs: 60, times: 3, raised: \(count), nextAtMs: 1794900060000}})
            """
        }
        _ = try await page(raised(2, 0))
        try await until("the answer is her reminder") { self.held.last?.content == .reminder("Call now.") }
        XCTAssertEqual(held[1].raised, 0)
        XCTAssertNil(held[1].keptQuiet)
        _ = try await page(raised(3, 1))
        try await until("it was raised again") { self.held.last?.raised == 1 }
        XCTAssertTrue(changes.contains { if case .changed(let item) = $0 { item.raised == 1 } else { false } })
        // She saw it on this device: her server hears so, and nothing counts as raised any more.
        await source.seen(held[1].id, in: .main)
        try await until("it is settled") { self.held.last?.raised == 0 }
        let heard = try await page("return JSON.stringify(window.acknowledged.map(one => [one.told, one.by]))")
        XCTAssertEqual(heard, #"[["turn:ws-1:m_ask_4:0","opened"]]"#)
    }

    func testAQuestionHerServerTellsOffersItsAnswersUnderItsNoticeAndAPressGivesThatAnswer() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        _ = try await page(Self.asks("q1", "May I use the key of the reports server?", ["allow", "always", "deny"]))
        try await until("the question stands") { self.held.count == 1 }
        XCTAssertEqual(held[0].offers, [])
        func action(_ answer: String, main: Bool = false) -> String {
            "{id: '\(answer)', label: '', main: \(main), target: {app: 'so.tilo.chat', resource: 'chain:messages', action: 'answer-question'}, arguments: {message: 'q1', answer: '\(answer)'}}"
        }
        _ = try await page("""
            tell({seq: 1, id: 'question:ws-1:q1', atMs: 1794900000000, kind: 'question', title: '', words: 'May I use the key of the reports server?',
              about: {workspace: 'ws-1', app: 'so.tilo.chat', resource: 'chat.messages/messages/q1'},
              mark: {important: false, why: {code: 'question'}}, reaches: true,
              actions: [\(action("allow", main: true)), \(action("always")), \(action("deny")),
                {id: 'elsewhere', label: 'Open the sheet', main: false, target: {app: 'so.tilo.sheets', resource: 'sheets', action: 'open'}, arguments: {}}]})
            """)
        try await until("its answers are offered") { self.held.first?.offers.isEmpty == false }
        // A permission that is to stay is not offered under a notice, nor what another app would have to do.
        XCTAssertEqual(held[0].offers, [Offer(id: "allow", title: "Allow", isMain: true), Offer(id: "deny", title: "Deny")])
        XCTAssertEqual(NoticePlan.notice(for: held[0], in: .main)?.offers.map(\.title), ["Allow", "Deny"])
        // What is not offered cannot be pressed.
        for refused in ["always", "elsewhere", "nothing"] {
            do {
                try await source.take(.init(refused), of: held[0].id, in: .main)
                XCTFail("\(refused) was taken")
            } catch let problem as SourceProblem {
                XCTAssertEqual(problem, .refused("This is no longer offered"))
            }
        }
        let before = try await page("return String(window.heard.filter(call => call.action === 'answer-question').length)")
        XCTAssertEqual(before, "0")
        // The press gives that answer the way the app's own button does, and her server hears which it was.
        try await source.take("allow", of: held[0].id, in: .main)
        let answered = try await page("return JSON.stringify(window.heard.filter(call => call.action === 'answer-question').map(call => [call.resource, call.args]))")
        XCTAssertEqual(JSON(text: answered), [["chain:messages", ["answer": "allow", "message": "q1"]]])
        let heard = try await page("return JSON.stringify(window.acknowledged.map(one => [one.told, one.by]))")
        XCTAssertEqual(heard, #"[["question:ws-1:q1","allow"]]"#)
        try await until("an answered question offers nothing more") { self.held.first?.offers == [] }
    }

    func testWhatCameWhileSheWasAwayIsAskedOnceAndLeadsToThePiecesSheHolds() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        listening.append(Task { for await since in self.source.sinceLeft() { self.sinces.append(since) } })
        try await enter(device: true, """
            window.byKind = true; window.holds = 60000;
            const thing = (seq, message, kind, words, more = {}) => ({seq, id: 'turn:ws-1:' + message + ':0', atMs: 1794900000000, kind,
              title: '', words, about: {workspace: 'ws-1', app: 'so.tilo.chat', resource: 'chat.messages/messages/' + message},
              mark: {important: false, why: {code: 'no-rule'}}, reaches: kind !== 'news', ...more});
            window.told = [thing(1, 'm_ask_5', 'news', 'Nine mails sorted.'),
              thing(2, 'q5', 'question', 'Send the reply?', {mark: {important: true, why: {code: 'question'}}})];
            window.since = {workspace: 'ws-1', away: true, back_at_ms: 1794900500000,
              resume: {target: {id: 'm_ask_5', kind: 'chat', label: 'Chat'},
                author: {name: 'Ada', rgb: [0, 0, 0], identity: 'ad', relation: 'reader', for_reader: false},
                at_ms: 1794899000000},
              attention: {state: 'attention-needed', attentionCount: 1, degradedSources: [], sources: [],
                waitingQuestions: [], waits: [window.told[1]], didAlone: [window.told[0]],
                cameIn: [thing(3, 'gone', 'news', '**An old** note')],
                tasksNeedingYou: [], tasksReadyForReview: [], tasksStopped: [], heldDrops: 0}};
            direct({id: 'm_ask_5', author: {agent: 'e-5'}, text: 'Sort the mail. (for the assistant)',
              cause: {kind: 'event', label: 'Sort the mail', key: 'k-5', person: {person: ADA}}});
            direct({id: 'm_reply_5', author: {agent: 'assistant'}, text: 'Nine mails sorted.', parent: 'm_ask_5'});
            \(Self.asks("q5", "Send the reply?", ["send", "no"]))
            """)
        try await until("what came meanwhile is said, with the pieces she holds") {
            (self.sinces.last ?? nil)?.didAlone.first?.item != nil && (self.sinces.last ?? nil)?.waits.first?.item != nil
        }
        let said = try XCTUnwrap(sinces.last ?? nil)
        XCTAssertEqual(said.left, Date(timeIntervalSince1970: 1_794_899_000))
        XCTAssertEqual(said.waits, [SinceLeft.Line(id: "turn:ws-1:q5:0", words: "Send the reply?", item: "chat.messages/messages/q5", isImportant: true)])
        XCTAssertEqual(said.didAlone, [SinceLeft.Line(id: "turn:ws-1:m_ask_5:0", words: "Nine mails sorted.", item: "chat.messages/messages/m_reply_5", state: .done)])
        // What she no longer holds a piece of is said without one, in plain words.
        XCTAssertEqual(said.cameIn, [SinceLeft.Line(id: "turn:ws-1:gone:0", words: "An old note", state: .done)])
        XCTAssertEqual(held.first?.keptQuiet, "This did not notify you: you have not said what is important to you.")
        let asked = try await page("return String(window.asks.filter(what => what === 'tilo.activity/workspace.activity summary').length)")
        XCTAssertEqual(asked, "1", "her server counts that stretch once, at her first look after it")
    }

    func testSinceYouLeftLiveUpdatesRetryAndStalePlaceGuards() async throws {
        // Live log updates waiting entries without re-asking summary.
        try await start(.agent(id: "assistant", name: "Assistant"))
        listening.append(Task { for await since in self.source.sinceLeft() { self.sinces.append(since) } })
        try await enter(device: true, """
            window.byKind=true;window.holds=60000;
            const thing=(seq,m,w)=>({seq,id:'turn:ws-1:'+m+':0',atMs:1794900000000,kind:'question',title:'',words:w,about:{workspace:'ws-1',app:'so.tilo.chat',resource:'chat.messages/messages/'+m},mark:{important:false,why:{code:'question'}},reaches:true});
            window.told=[thing(2,'q5','Send?'),thing(3,'q6_unloaded','Approve?'),thing(4,'q7','Cancel?')];
            window.since={workspace:'ws-1',away:true,back_at_ms:1794900500000,attention:{state:'attention-needed',attentionCount:3,degradedSources:[],sources:[],waitingQuestions:[],waits:[...window.told],didAlone:[],cameIn:[],tasksNeedingYou:[],tasksReadyForReview:[],tasksStopped:[],heldDrops:0}};
            \(Self.asks("q5", "Send?", ["send", "no"]))
            \(Self.asks("q7", "Cancel?", ["yes", "no"]))
            """)
        try await until("3 waits") { ((self.sinces.last ?? nil)?.waits ?? []).count == 3 }
        _ = try await page("const b=id=>window.told.find(o=>o.id===id);tell({...b('turn:ws-1:q5:0'),seq:5,acknowledged:{atMs:1794900100000,device:'phone',by:'opened'}});tell({...b('turn:ws-1:q6_unloaded:0'),seq:6,resolved:{atMs:1794900150000,device:'phone',by:'answered'}});")
        try await until("unloaded resolves") { (self.sinces.last ?? nil)?.waits[1].state == .done }
        XCTAssertEqual((sinces.last ?? nil)?.waits.map(\.state), [.waiting, .done, .waiting])
        _ = try await page("const b=id=>window.told.find(o=>o.id===id);tell({...b('turn:ws-1:q5:0'),seq:7,resolved:{atMs:1794900200000,device:'phone',by:'answered'}});tell({...b('turn:ws-1:q7:0'),seq:8,withdrawnAtMs:1794900250000});")
        try await until("resolved+withdrawn") { (self.sinces.last ?? nil)?.waits.map(\.state) == [.done, .done, .takenBack] }
        let summaryAsks1 = try await page("return String(window.asks.filter(w=>w==='tilo.activity/workspace.activity summary').length)")
        XCTAssertEqual(summaryAsks1, "1")

        // Retried summary preserves already-resolved entry from cached live log.
        try await start(.agent(id: "assistant", name: "Assistant")); source.firstPause = .milliseconds(250); sinces = []
        listening.append(Task { for await since in self.source.sinceLeft() { self.sinces.append(since) } })
        try await enter(device: true, """
            window.byKind=true;window.holds=60000;window.sinceFailCount=1;
            const q5={seq:2,id:'turn:ws-1:q5:0',atMs:1794900000000,kind:'question',title:'',words:'Send?',about:{workspace:'ws-1',app:'so.tilo.chat',resource:'chat.messages/messages/q5'},mark:{important:false,why:{code:'question'}},reaches:true};
            window.told=[q5];window.since={workspace:'ws-1',away:true,back_at_ms:1794900500000,attention:{state:'attention-needed',attentionCount:1,degradedSources:[],sources:[],waitingQuestions:[],waits:[q5],didAlone:[],cameIn:[],tasksNeedingYou:[],tasksReadyForReview:[],tasksStopped:[],heldDrops:0}};
            \(Self.asks("q5", "Send?", ["send", "no"]))
            """)
        try await until("first failed") { (try? await self.page("return String(window.asks.filter(w=>w==='tilo.activity/workspace.activity summary').length)")) == "1" }
        _ = try await page("tell({...window.told[0],seq:5,resolved:{atMs:1794900200000,device:'phone',by:'answered'}})")
        try await until("retried arrived") { (self.sinces.last ?? nil)?.waits.count == 1 }
        XCTAssertEqual((sinces.last ?? nil)?.waits[0].state, .done)
        let summaryAsks2 = try await page("return String(window.asks.filter(w=>w==='tilo.activity/workspace.activity summary').length)")
        XCTAssertEqual(summaryAsks2, "2")

        // ToldSince.updated ignores stale seqs and updates newer seqs in place.
        func make(_ seq: Int, _ id: String, kind: String = "question", resolved: Bool = false, withdrawn: Bool = false) throws -> ToldThing {
            var o: [String: JSON] = ["id": .string(id), "seq": .number(Double(seq)), "atMs": .number(1_794_900_000_000), "kind": .string(kind), "words": .string("W\(seq)"), "reaches": .bool(kind == "question")]
            if resolved { o["resolved"] = .object(["atMs": .number(1), "by": .string("answered")]) }
            if withdrawn { o["withdrawnAtMs"] = .number(1_794_900_200_000) }
            return try XCTUnwrap(ToldThing(.object(o)))
        }
        let initial = ToldSince(left: Date(timeIntervalSince1970: 1_794_899_000), waits: [try make(5, "w1"), try make(6, "w2")], didAlone: [try make(4, "d1", kind: "news")], cameIn: [try make(3, "c1", kind: "news")])
        XCTAssertEqual(initial.updated(with: [try make(4, "w1", resolved: true), try make(5, "w1", resolved: true)]), initial)
        let updated = initial.updated(with: [try make(7, "w1", resolved: true), try make(8, "d1", kind: "news", withdrawn: true), try make(9, "c1", kind: "news", withdrawn: true)])
        XCTAssertTrue(updated.waits.map(\.id) == ["w1", "w2"] && !updated.waits[0].waits && updated.didAlone[0].isWithdrawn && updated.cameIn[0].isWithdrawn)
    }

    func testTheAssistantViewNamesTheWorkspaceTheAssistantWorksInAndNoOther() async throws {
        try await start(.assistant)
        listening.append(Task { for await facts in self.source.supervision() { self.supervisions.append(facts) } })
        try await enter(device: true, "window.byKind = true; window.agents = [kept('reed', {name: 'Reed'})]")
        try await until("the workspace the assistant works in is named") { self.supervisions.last?.workspaces == ["Ada's workspace"] }
        XCTAssertEqual(Wording().workspaces(try XCTUnwrap(supervisions.last)).second, "Your assistant works in this workspace.")
    }

    func testWhereTheAppFoundNoAssistantTheAssistantViewNamesNoWorkspace() async throws {
        try await start()
        listening.append(Task { for await facts in self.source.supervision() { self.supervisions.append(facts) } })
        try await enter(device: true)
        try await until("what her server keeps was read") { self.supervisions.last?.importance.isEmpty == false }
        XCTAssertEqual(supervisions.last?.workspaces, [])
    }

    // MARK: The first run

    func testPausedPrimaryIsNotReplacedByALaterActiveAgentOrAStalePage() async throws {
        try await start(.assistant)
        try await run("""
            window.wholeRows = true;
            window.agents = [kept('b', {name:'Assistant', on_host:true}),
                             kept('a', {name:'Primary', state:'paused', on_host:true})]
            window.pageAgents = [kept('b',{state:'active'})];
            location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)
            """)
        try await until("paused") { self.setups.last == .assistantStopped(.paused) }
        try await run("touch()")
        try await source.makeAssistant()
        try await until("still paused") { self.setups.last == .assistantStopped(.paused) }
        XCTAssertNil(source.assistant)
        XCTAssertNil(source.recipient)
        let writes = try await page("return JSON.stringify(window.asks.filter(k=>k !== 'chat read' && (k.startsWith('chat ') || k.startsWith('tilo.models '))))")
        XCTAssertEqual(writes, "[]")
        try await run("window.agents = []; touch()")
        try await source.makeAssistant()
        let created = try await page("return String(window.asks.filter(k=>k==='chat create-agent').length)")
        XCTAssertEqual(created, "0")
    }

    func testAnOffHostPrimaryRemainsOffHostAcrossRefreshAndAnExplicitCheck() async throws {
        try await start(.assistant)
        try await run("window.agents=[kept('a',{name:'Assistant',on_host:false})]; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("off host") { self.setups.last == .assistantStopped(.offHost) }
        try await source.makeAssistant()
        XCTAssertNil(source.recipient)
        try await run("window.agents[0].on_host=true")
        try await source.makeAssistant()
        try await until("owner changed placement") { self.setups.last == .ready }
        try await run("window.agents[0].state={$variant:'paused'}; touch()")
        try await until("pause observed on refresh") { self.setups.last == .assistantStopped(.paused) }
        XCTAssertNil(source.recipient)
        let writes = try await page("return JSON.stringify(window.asks.filter(k=>k.startsWith('chat ') && k!=='chat read'))")
        XCTAssertEqual(writes, "[]")
    }

    func testAnUnknownOwnerStateCannotStartOnboarding() async throws {
        try await start(.assistant)
        try await run("window.agents=[kept('a',{state:'unrecognized'})]; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("unavailable") { if case .noAssistant = self.setups.last { true } else { false } }
        XCTAssertNil(source.recipient)
        let writes = try await page("return JSON.stringify(window.asks.filter(k=>k.startsWith('chat ') && k!=='chat read'))")
        XCTAssertEqual(writes, "[]")
    }

    func testALatePausedRootWinsOverAnInitiallyEmptyRoster() async throws {
        try await start(.assistant)
        try await run("""
            window.hideFirst = true; window.wholeRows = true;
            window.agents = [kept('a',{state:'paused'})];
            location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)
            """)
        try await until("late pause") { self.setups.last == .assistantStopped(.paused) }
        let asks = try await page("return JSON.stringify(window.asks.filter(k=>k.startsWith('chat ')))")
        XCTAssertEqual(asks, #"["chat read","chat read"]"#)
        XCTAssertNil(source.recipient)
    }

    func testMissingCreateReceiptOnlyAllowsReconciliationByReading() async throws {
        try await start(.assistant)
        try await run("window.agents=[]; window.loseReceipt=true; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("receipt unclear") { if case .noAssistant = self.setups.last { true } else { false } }
        try await run("window.agents = []")
        try await source.makeAssistant()
        XCTAssertNil(source.recipient)
        try await run("window.agents = [kept('assistant')]")
        try await source.makeAssistant()
        try await until("original agent found") { self.setups.last == .ready }
        let writes = try await page("return JSON.stringify(window.asks.filter(k=>k.startsWith('chat ') && k !== 'chat read'))")
        XCTAssertEqual(writes, #"["chat create-agent"]"#)
    }

    /// Chat's own name for an agent that the workspace's server answers for.
    private static let answeredByServer = "on_host"

    /// The workspace's agents by id, each with whether its server was told to answer for it.
    private func agentsKept() async throws -> String {
        try await page("return JSON.stringify(window.agents.map(one => [one.id, one[flag] ?? false]))", ["flag": Self.answeredByServer])
    }

    /// Whom Chat's own send was last asked to send to.
    private func sentTo() async throws -> JSON? {
        JSON(text: try await page("return JSON.stringify(window.heard.filter(h => h.action === 'send').map(h => h.args.to[0]))"))
    }

    /// A start that finds its assistant: from the moment the page is in until the main chat
    /// stands the source says one thing, that it looks, and never that anything is being made.
    func testAStartThatFindsItsAssistantSaysOneThingUntilTheMainChatStands() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.agents = [kept('reed', {name: 'Reed'})]")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        XCTAssertEqual(Array(setups.drop { $0 == .unknown }), [.findingAssistant, .ready],
                       "between the look for her assistant and the main chat that stands something else was said")
        let made = try await page("return String(window.asks.filter(what => what === 'chat create-agent').length)")
        XCTAssertEqual(made, "0")
    }

    /// A first start, where the person keeps no assistant and one is made: only then is it said
    /// that an assistant is being made, between the look and the main chat that stands.
    func testOnlyAStartThatMakesAnAssistantSaysThatOneIsBeingMade() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.agents = []")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let said = Array(setups.drop { $0 == .unknown })
        XCTAssertEqual(said.count, 3, "\(said)")
        XCTAssertEqual(said.first, .findingAssistant)
        XCTAssertEqual(said.last, .ready)
        XCTAssertFalse([.unknown, .findingAssistant].contains(said.dropFirst().first), "nothing said that her assistant was being made: \(said)")
        XCTAssertEqual(said, [.findingAssistant, .makingAssistant, .ready])
        let made = try await page("return String(window.asks.filter(what => what === 'chat create-agent').length)")
        XCTAssertEqual(made, "1")
    }

    func testWhereThePersonKeepsNoAssistantTheAppMakesItOnTheirServersWordAndWritesToIt() async throws {
        try await start(.assistant)
        // The workspace keeps agents, and none of them is hers to write to: another person's,
        // one an outside client connects as, one that was retired, and a sub-agent of hers.
        try await enter(device: true, """
            window.byKind = true;
            window.agents = [kept('scout', {keeper: {person: 'ff'.repeat(32)}}), kept('bridge', {mcp_client: 'client-1'}),
              kept('old', {state: {$variant: 'retired'}}), kept('helper', {sub: {role: 'Researcher', stands: {$variant: 'working'}}})]
            """)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        XCTAssertEqual(setups.first { $0 != .unknown }, .findingAssistant)
        // Her server was read first, and only its word that she keeps none made one: Chat's own
        // action with a name and nothing else. The host chooses where it runs.
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('chat ')).map(what => what.split(' ')[1]))")
        let steps = JSON(text: asked)?.array?.compactMap(\.string) ?? []
        XCTAssertEqual(steps.first, "read")
        XCTAssertEqual(steps.filter { $0 != "read" }, ["create-agent"])
        let with = try await page("return JSON.stringify(window.madeWith)")
        XCTAssertEqual(with, #"{"name":"Assistant"}"#)
        let kept = try await agentsKept()
        XCTAssertEqual(kept, #"[["scout",false],["bridge",false],["old",false],["helper",false],["assistant",false]]"#)
        // The main chat is her conversation with it.
        try await source.send(Draft(text: "Good morning"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "assistant", "name": "Assistant"]])
        try await until("what was sent stands in the main chat") { self.held.map(self.words) == ["Good morning"] }
        // Nothing was made through the page's own window.
        let throughPage = try await page("return String(window.heard.filter(h => h.action === 'create-agent').length)")
        XCTAssertEqual(throughPage, "0")
    }

    /// The workspace's agents that are not retired, by id.
    private func agentsActive() async throws -> String {
        try await page("return JSON.stringify(window.agents.filter(one => one.state.$variant === 'active').map(one => one.id))")
    }

    func testAConcurrentEarlierAssistantIsSelectedWithoutRetiringEitherAgent() async throws {
        try await start(.assistant)
        // The other device created the earlier root.
        try await enter(device: true, "window.byKind = true; window.agents = []; window.twin = {created_at: 1794900000500}")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('chat ') && !what.endsWith(' read')).map(what => what.split(' ')[1]))")
        let steps = JSON(text: asked)?.array?.compactMap(\.string) ?? []
        XCTAssertEqual(steps, ["create-agent"])
        let active = try await agentsActive()
        XCTAssertEqual(active, #"["twin","assistant"]"#)
        let kept = try await agentsKept()
        XCTAssertEqual(kept, #"[["twin",false],["assistant",false]]"#)
        try await source.send(Draft(text: "Good morning"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "twin", "name": "Assistant"]])
    }

    func testAConcurrentLaterAssistantWithTheSameNameIsLeftAlone() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.agents = []; window.twin = {created_at: 1794900090000}")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let active = try await agentsActive()
        XCTAssertEqual(active, #"["twin","assistant"]"#)
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "assistant", "name": "Assistant"]])
    }

    func testAnAgentMadeInTheSameMomentThatHerServerAlreadyAnswersForIsNotTakenBack() async throws {
        try await start(.assistant)
        // Made after this device's and already answered for by her server: it is hers to keep.
        try await enter(device: true, "window.byKind = true; window.agents = []; window.twin = {created_at: 1794900090000, \(Self.answeredByServer): true}")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let active = try await agentsActive()
        XCTAssertEqual(active, #"["twin","assistant"]"#)
        let asked = try await page("return String(window.asks.filter(what => what === 'chat retire-agent').length)")
        XCTAssertEqual(asked, "0")
    }

    func testAnAgentSheNamedHerselfInTheSameMomentIsNotTakenBack() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.agents = []; window.twin = {created_at: 1794900090000, name: 'Reed'}")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let active = try await agentsActive()
        XCTAssertEqual(active, #"["twin","assistant"]"#)
    }

    func testLateRosterVisibilityOnlyRepeatsReads() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.agents = []; window.late = 2")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        XCTAssertFalse(setups.contains { if case .noAssistant = $0 { true } else { false } }, "a sentence was said on the way")
        let kept = try await agentsKept()
        XCTAssertEqual(kept, #"[["assistant",false]]"#)
        let made = try await page("return String(window.asks.filter(what => what === 'chat create-agent').length)")
        XCTAssertEqual(made, "1", "it is made once, however often the rest is asked")
    }

    func testAnExistingAssistantWithUnknownPlacementIsNotReconfigured() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.agents = [kept('assistant', {name: 'Assistant'}), kept('reed', {name: 'Reed', created_at: 1794900005000})]")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let kept = try await agentsKept()
        XCTAssertEqual(kept, #"[["assistant",false],["reed",false]]"#)
        let made = try await page("return String(window.asks.filter(what => what === 'chat create-agent').length)")
        XCTAssertEqual(made, "0")
    }

    func testAnAssistantThePersonKeepsIsFoundAndNoneIsMade() async throws {
        try await start(.assistant)
        // Two of hers: the earliest made is the assistant.
        try await enter(device: true, """
            window.byKind = true;
            window.agents = [kept('later', {name: 'Later', created_at: 1794900005000}), kept('reed', {name: 'Reed', created_at: 1794900001000}),
              kept('scout', {keeper: {person: 'ff'.repeat(32)}, created_at: 1794900000000})]
            """)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "reed", "name": "Reed"]])
        let changed = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('chat ') && !what.endsWith(' read')))")
        XCTAssertEqual(changed, "[]")
    }

    /// As the second site's server answered on 17 November 2026: its list holds each agent
    /// whole, the keeper a bare key and the state a bare word, and it offers no read of one agent.
    func testAServerThatSaysEachAgentWholeInItsListIsTakenAtItsWordAndTheAssistantIsMade() async throws {
        try await start(.assistant)
        try await enter(device: true, """
            window.byKind = true; window.wholeRows = true;
            window.agents = [kept('scout', {keeper: 'ff'.repeat(32), state: 'active'})]
            """)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        // None of hers was listed, so one was made.
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('chat ')).map(what => what.split(' ')[1]))")
        XCTAssertEqual(JSON(text: asked)?.array?.compactMap(\.string).filter { $0 != "read" }, ["create-agent"])
        let kept = try await agentsKept()
        XCTAssertEqual(kept, #"[["scout",false],["assistant",false]]"#)
        try await source.send(Draft(text: "Good morning"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "assistant", "name": "Assistant"]])
    }

    func testAServerThatSaysEachAgentWholeInItsListIsTakenAtItsWordAndTheAssistantIsFound() async throws {
        try await start(.assistant)
        try await enter(device: true, """
            window.byKind = true; window.wholeRows = true;
            window.agents = [kept('reed', {name: 'Reed', keeper: ADA, state: 'active'}),
              kept('gone', {keeper: ADA, state: 'retired', created_at: 1794800000000})]
            """)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "reed", "name": "Reed"]])
        // Nothing was made, and no agent's own read was asked for.
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('chat ') && !what.endsWith(' read')))")
        XCTAssertEqual(asked, "[]")
    }

    /// As main's page does once after it let a device in: it starts over while its server is asked.
    func testAPageThatStartsOverWhileItsServerIsAskedLeavesNoWrongSentenceAndIsAskedAgainOnceItIsIn() async throws {
        try await start(.assistant)
        try await run("window.byKind = true; window.hangs = true; window.agents = [kept('reed', {name: 'Reed'})]; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("her server is asked for the agents") {
            (try? await self.page("return String(window.asks.includes('chat read'))")) == "true"
        }
        XCTAssertEqual(setups.last, .findingAssistant)
        // The page starts over under the ask, and is in again a moment later.
        try await run("document.documentElement.dataset.entry = ''; document.documentElement.dataset.arrival = 'load'")
        try await until("the page is on its way in again") { if case .arriving = self.source.engine.state { true } else { false } }
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(setups.last, .findingAssistant, "nothing is said while the page is on its way in")
        try await run("window.hangs = false; enter(true)")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        XCTAssertFalse(setups.contains { if case .noAssistant = $0 { true } else { false } })
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "reed", "name": "Reed"]])
    }

    /// As main's page did once in the proof against a site: it was in before it handed over its device's entry.
    func testAPageThatHandsOverItsDevicesEntryAMomentAfterItIsInIsWaitedFor() async throws {
        try await start(.assistant)
        try await run("""
            window.byKind = true; window.agents = [kept('reed', {name: 'Reed'})]; location.hash = '#/w/ws-1/so.tilo.chat'; enter(false);
            setTimeout(() => enter(true), 700)
            """)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        XCTAssertFalse(setups.contains { if case .noAssistant = $0 { true } else { false } })
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "reed", "name": "Reed"]])
    }

    func testAnUnansweredAskForThePersonsOwnWorkspaceIsAskedAgainAndTheAssistantIsMadeThere() async throws {
        try await start(.assistant, livesInOwn: true)
        // Her server does not say at first which workspace is her own; a moment later it does.
        try await run("""
            window.byKind = true; window.agents = [];
            const own = await device.ownWorkspace();
            window.noOwn = true; location.hash = '#/@' + own.origin.slice(8) + '/w/' + own.id + '/so.tilo.chat'; enter(true);
            setTimeout(() => { window.noOwn = false; }, 500)
            """)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        XCTAssertFalse(setups.contains { if case .noAssistant = $0 { true } else { false } })
        let made = try await agentsKept()
        XCTAssertEqual(made, #"[["assistant",false]]"#)
    }

    func testWhereTheServerRefusesToMakeOneTheMainChatSaysWhyAndAskingAgainMakesIt() async throws {
        try await start(.assistant)
        try await run("window.byKind = true; window.agents = []; window.mayNotMake = true; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("the server's refusal is said") {
            self.setups.last == .noAssistant("Your role in this workspace may not make an agent")
        }
        do {
            try await source.send(Draft(text: "Hello"), to: .main)
            XCTFail("something was sent to nobody")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("You have no assistant in this workspace yet"))
        }
        // Asked again once the server lets her, it is made.
        try await run("window.mayNotMake = false")
        try await source.makeAssistant()
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let made = try await agentsKept()
        XCTAssertEqual(made, #"[["assistant",false]]"#)
    }

    func testAnAssistantIsMadeInThePersonsOwnWorkspaceAndNowhereElse() async throws {
        try await start(.assistant, livesInOwn: true)
        try await run("window.byKind = true; window.agents = []; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("the person's own workspace is asked for") { !self.asked.isEmpty }
        // Nothing was made where the link led.
        var made = try await page("return String(window.agents.length)")
        XCTAssertEqual(made, "0")
        try await run("location.hash = '#/@host.example:8443/w/own-7/so.tilo.chat'")
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        made = try await agentsKept()
        XCTAssertEqual(made, #"[["assistant",false]]"#)
    }

    func testWhereTheServerDoesNotSayWhichWorkspaceIsThePersonsOwnNoAssistantIsMade() async throws {
        try await start(.assistant, livesInOwn: true)
        try await run("window.byKind = true; window.agents = []; window.noOwn = true; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("the main chat says why") {
            self.setups.last == .noAssistant("Your assistant lives in your own workspace, and this Tilo did not say which one that is")
        }
        let made = try await page("return String(window.agents.length)")
        XCTAssertEqual(made, "0")
    }

    func testAServerThatDoesNotSayItsAgentsWholeIsNotTakenAtItsWordAndNoneIsMade() async throws {
        try await start(.assistant)
        // Her server lists an agent and lets her device read nothing of it: whether it is hers
        // is not known, so nothing says that she keeps none.
        try await run("window.byKind = true; window.agents = [kept('reed', {name: 'Reed'})]; window.rowsOnly = true; location.hash = '#/w/ws-1/so.tilo.chat'; enter(true)")
        try await until("the main chat says so") {
            self.setups.last == .noAssistant("This Tilo does not let an app find or make your assistant yet")
        }
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('chat ') && !what.endsWith(' read')))")
        XCTAssertEqual(asked, "[]")
        let kept = try await agentsKept()
        XCTAssertEqual(kept, #"[["reed",false]]"#)
    }

    func testAPageThatReachesNoServerFindsTheAssistantInWhatItHoldsAndMakesNone() async throws {
        try await start(.assistant)
        try await enter(device: false, "window.byKind = true; window.pageAgents = [kept('reed', {name: 'Reed'})]")
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "reed", "name": "Reed"]])
        let made = try await page("return String(window.heard.filter(h => h.action === 'create-agent').length)")
        XCTAssertEqual(made, "0")
    }

    func testWhereNothingOffersTheWorkspacesAgentsTheMainChatSaysSoAndFindsThemWhenThePageHoldsThem() async throws {
        try await start(.assistant)
        try await run("window.byKind = true; location.hash = '#/w/ws-1/so.tilo.chat'; enter(false)")
        try await until("the main chat says so") {
            self.setups.last == .noAssistant("This Tilo does not let an app find or make your assistant yet")
        }
        // An agent the page holds a moment later is found at the page's next word. None is made.
        try await run("window.pageAgents = [kept('reed', {name: 'Reed'})]; touch()")
        try await until("the assistant is found") { if case .noAssistant = self.setups.last { false } else { true } }
        try await source.send(Draft(text: "Hello"), to: .main)
        let sent = try await sentTo()
        XCTAssertEqual(sent, [["kind": "agent", "id": "reed", "name": "Reed"]])
        let made = try await page("return String(window.heard.filter(h => h.action === 'create-agent').length)")
        XCTAssertEqual(made, "0")
    }

    func testWithNoProviderLinkedTheMainChatOffersTheStepAndTheKeyGoesToThePersonsServerOnly() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.unlinked = true; window.agents = [kept('assistant', {name: 'Assistant'})]")
        let linkable = [ProviderChoice(id: "anthropic", name: "Anthropic"), ProviderChoice(id: "gemini", name: "Google Gemini"),
                        ProviderChoice(id: "openai", name: "OpenAI"), ProviderChoice(id: "openrouter", name: "OpenRouter")]
        try await until("the step is offered") { self.setups.last == .needsProvider(linkable) }
        do {
            _ = try await source.link("anthropic", key: Secret(""))
            XCTFail("nothing was taken for a key")
        } catch let problem as SourceProblem {
            XCTAssertEqual(problem, .refused("Nothing was typed"))
        }
        // A made-up key, typed as into the protected field.
        let typed = "sk-made-up-and-typed-into-the-protected-field"
        let offered = try await source.link("anthropic", key: Secret(typed))
        let two = [ModelChoice(id: "anthropic/m-1", name: "Model one", provider: "Anthropic"),
                   ModelChoice(id: "anthropic/m-2", name: "Model two", provider: "Anthropic")]
        XCTAssertEqual(offered, two, "the models are the ones her server listed")
        try await until("the models are offered in the main chat") { self.setups.last == .needsModel(two) }
        // Her server got the key, in the one ask that keeps it.
        let keys = try await page("return JSON.stringify(window.keys)")
        XCTAssertEqual(keys, "[\"\(typed)\"]")
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('tilo.models ') && !what.endsWith(' list')))")
        XCTAssertEqual(asked, #"["tilo.models add-preset","tilo.models set-key","tilo.models refresh-models"]"#)
        // It stands nowhere else: in nothing Chat was asked, in no message, nowhere in the
        // page's document, and in nothing the app says or keeps.
        let leaked = try await page("return String(JSON.stringify([window.messages, window.heard, window.asks]).includes(typed)) + ' ' + String(document.documentElement.outerHTML.includes(typed))",
                                    ["typed": typed])
        XCTAssertEqual(leaked, "false false")
        XCTAssertFalse(String(describing: setups).contains(typed))
        XCTAssertFalse(String(describing: changes).contains(typed))
        XCTAssertFalse(String(describing: defaults.dictionaryRepresentation()).contains(typed))
        // The model that answers and works is one of those her server listed: one ask for both.
        try await source.choose("anthropic/m-2", for: .request, .task)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
        let chosen = try await page("return String(window.asks.filter(what => what === 'tilo.models set-assignments').length) + ' ' + JSON.stringify(window.assignments.map(row => row.kind))")
        XCTAssertEqual(chosen, #"1 ["request","task"]"#)
    }

    /// Nothing is said to stand in the way no more before a model stands for the kind of work a
    /// turn in the main chat is worked as: a message sent in between found no model linked.
    func testNothingIsSaidToBeReadyBeforeAModelStandsForTheKindATurnIsWorkedAs() async throws {
        try await start(.assistant)
        try await enter(device: true, "window.byKind = true; window.unlinked = true; window.agents = [kept('assistant', {name: 'Assistant'})]")
        try await until("the step is offered") { if case .needsProvider = self.setups.last { true } else { false } }
        // A made-up key, typed as into the protected field.
        _ = try await source.link("anthropic", key: Secret("sk-made-up-and-typed-into-the-protected-field"))
        try await until("the models are offered in the main chat") { if case .needsModel = self.setups.last { true } else { false } }
        // As a choice that reached her server for the answering alone.
        try await source.choose("anthropic/m-2", for: .request)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertNotEqual(setups.last, .ready, "the app said that nothing stands in the way while no model stood for the work of a turn")
        try await source.choose("anthropic/m-2", for: .task)
        try await until("nothing more stands in the way") { self.setups.last == .ready }
    }

    func testAPersonComesBackToAProviderTheyLinkedAndItsNewKeyTakesTheOldOnesPlaceOnTheirServer() async throws {
        try await start(.assistant)
        // A person whose server keeps one provider with its key, and whose main chat answers on a model of it.
        try await enter(device: true, """
            window.byKind = true; window.unlinked = true; window.agents = [kept('assistant', {name: 'Assistant'})];
            window.added = [{id: 'p-7', name: 'OpenRouter', protocol: 'openrouter', endpoint: 'https://openrouter.example',
              configured: true, models: [{id: 'm-1', label: 'Model one'}], defaultModel: 'm-1'}];
            window.assignments = [{kind: 'request', provider: 'p-7', model: 'm-1'}, {kind: 'task', provider: 'p-7', model: 'm-1'}]
            """)
        try await until("nothing stands in the way of an answer") { self.setups.last == .ready }
        // The step they come back to offers the provider they linked, said to be linked, and the
        // rest their server links by name. The one they linked is not offered a second time.
        let offered = try await source.providers()
        XCTAssertEqual(offered, [ProviderChoice(id: "p-7", name: "OpenRouter", isLinked: true), ProviderChoice(id: "anthropic", name: "Anthropic"),
                                 ProviderChoice(id: "gemini", name: "Google Gemini"), ProviderChoice(id: "openai", name: "OpenAI")])
        let said = setups.count
        // Another made-up key, typed as into the protected field, for the provider that is linked.
        let typed = "sk-made-up-second-key-typed-into-the-protected-field"
        let models = try await source.link("p-7", key: Secret(typed))
        XCTAssertEqual(models, [ModelChoice(id: "p-7/m-1", name: "Model one", provider: "OpenRouter"),
                                ModelChoice(id: "p-7/m-2", name: "Model two", provider: "OpenRouter")])
        // The provider keeps its place on their server: it is not added again, only its key is set.
        let asked = try await page("return JSON.stringify(window.asks.filter(what => what.startsWith('tilo.models ') && !what.endsWith(' list')))")
        XCTAssertEqual(asked, #"["tilo.models set-key","tilo.models refresh-models"]"#)
        let keys = try await page("return JSON.stringify(window.keys)")
        XCTAssertEqual(keys, "[\"\(typed)\"]")
        // The model they chose stands, and nothing came to stand in the way of an answer.
        let assigned = try await page("return JSON.stringify(window.assignments)")
        XCTAssertEqual(assigned, #"[{"kind":"request","provider":"p-7","model":"m-1"},{"kind":"task","provider":"p-7","model":"m-1"}]"#)
        XCTAssertEqual(setups.dropFirst(said).filter { $0 != .ready }, [])
        XCTAssertEqual(setups.last, .ready)
        // The key stands nowhere else.
        let leaked = try await page("return String(JSON.stringify([window.messages, window.heard, window.asks]).includes(typed)) + ' ' + String(document.documentElement.outerHTML.includes(typed))",
                                    ["typed": typed])
        XCTAssertEqual(leaked, "false false")
        XCTAssertFalse(String(describing: setups).contains(typed))
        XCTAssertFalse(String(describing: changes).contains(typed))
        XCTAssertFalse(String(describing: defaults.dictionaryRepresentation()).contains(typed))
    }

    func testWhatThePageAsksBeforePairingIsWhereTheAppStandsAndOnlyThePersonsAnswerPressesIt() async throws {
        try await start()
        let whose = "You are adding this device to Ada Lovelace’s devices. If that is not you, stop."
        let server = "The server that adds it is this site’s own, tilo.test."
        _ = try await page("askWhose(whose, server); return ''", ["whose": whose, "server": server])
        let ask = PairingAsk(heading: "Add this device?", said: [whose, server], go: "Add this device", stop: "Stop", site: Self.site)
        try await until("the app stands at the question") { self.sessions.last == .asked(ask) }
        // Nothing answers for the person.
        try await Task.sleep(for: .milliseconds(300))
        let untouched = try await page("return String(window.agreed)")
        XCTAssertEqual(untouched, "undefined")
        await source.answerPairing(goOn: true)
        let agreed = try await page("return String(window.agreed)")
        XCTAssertEqual(agreed, "true")
    }

    func testSigningOutForgetsThePersonAndWhatWasHeld() async throws {
        try await start()
        try await enter("post({id: 'm1', channel: 'c_chat', author: ADA, text: 'Good morning'})")
        XCTAssertEqual(held.count, 1)
        await source.signOut()
        try await until("the app is signed out") { self.sessions.last == .signedOut }
        XCTAssertNil(defaults.string(forKey: "TiloLiveRoute"))
        XCTAssertNil(defaults.array(forKey: "TiloLivePerson"))
        XCTAssertTrue(held.isEmpty)
    }

    // MARK: Told while the app is closed

    /// An address as Apple's service would give one. It is made up, as is everything here.
    private static let madeUpAddress = AssistantCore.PushAddress(use: .notices, token: Data(repeating: 0xab, count: 32), service: .development,
                                                   app: "so.tilo.assistant")

    /// What her server was handed, said so that no token and no key stands in a test's words.
    private func handedOver() async throws -> String {
        try await page("""
            return JSON.stringify(window.registered.map(one => [one.token === 'ab'.repeat(32), one.environment, one.topic,
              one.key.p256dh.length, one.key.p256dh.slice(0, 2), one.key.auth.length]))
            """)
    }

    func testABuildWithoutThePushRightHandsHerServerNoAddressAndAsksItNothing() async throws {
        try await start(.agent(id: "assistant", name: "Assistant"))
        try await enter(device: true)
        await source.register(Self.madeUpAddress)
        await source.unregister()
        let asked = try await page("return JSON.stringify([window.registered.length, window.unregistered])")
        XCTAssertEqual(asked, "[0,0]")
    }

    func testADeviceHandsHerServerItsAddressWithAKeyOfItsOwnAndAPieceCarriesTheNameAPushGivesIt() async throws {
        let keys = MemoryClosedKeys()
        try await start(.agent(id: "assistant", name: "Assistant"), closedKeys: keys)
        try await enter(device: true, "window.byKind = true; window.holds = 60000")
        XCTAssertNil(keys.read(), "a key was made before any address came")
        await source.register(Self.madeUpAddress)
        let handed = try await handedOver()
        XCTAssertEqual(handed, #"[[true,"development","so.tilo.assistant",130,"04",32]]"#)
        // The key her server seals for is the one this device keeps, and no other.
        let kept = try XCTUnwrap(keys.read())
        let halves = try await page("return JSON.stringify([window.registered[0].key.p256dh, window.registered[0].key.auth])")
        XCTAssertTrue(halves == #"["\#(kept.handedOver.p256dh)","\#(kept.handedOver.auth)"]"#, "her server was handed another key than the one kept")
        // Only an address for notifications is handed over.
        await source.register(AssistantCore.PushAddress(use: .activityStart, token: Data(repeating: 0xcd, count: 32)))
        // At the next launch the system gives the address again: handed over again, with the same key.
        await source.register(Self.madeUpAddress)
        let again = try await page("return JSON.stringify([window.registered.length, window.registered[1].key.p256dh === window.registered[0].key.p256dh])")
        XCTAssertEqual(again, "[2,true]")
        XCTAssertEqual(keys.kept, 1)

        // A thing her server tells her of: its piece carries the name a push gives it on this device.
        _ = try await page("""
            direct({id: 'm_ask_1', author: {agent: 'e-9'}, text: 'Remind me to stretch. (for the assistant)',
              cause: {kind: 'reminder', label: 'Stretch', key: 'k-1', person: {person: ADA}}});
            direct({id: 'm_reply_1', author: {agent: 'assistant'}, text: 'Time to stretch.', parent: 'm_ask_1'});
            return 'said'
            """)
        try await until("the answer stands under the reminder's line") { self.held.last?.task?.title == "Stretch" }
        XCTAssertNil(held.last?.toldAs)
        _ = try await page(Self.told(1, "reminder", about: "m_ask_1", title: "Stretch") + "; return 'told'")
        let name = kept.name(of: "turn:ws-1:m_ask_1:0")
        try await until("the piece carries the name a push gives it") { self.held.last?.toldAs == name }

        await source.unregister()
        let forgotten = try await page("return String(window.unregistered)")
        XCTAssertEqual(forgotten, "1")
    }

    func testAnAddressThatComesBeforeTheDeviceIsInWaitsUntilItIs() async throws {
        let keys = MemoryClosedKeys()
        try await start(.agent(id: "assistant", name: "Assistant"), closedKeys: keys)
        await source.register(Self.madeUpAddress)
        XCTAssertNil(keys.read())
        try await enter(device: true)
        try await until("her server has the address") { (try? await self.handedOver()) == #"[[true,"development","so.tilo.assistant",130,"04",32]]"# }
        XCTAssertEqual(keys.kept, 1)
    }

    func testTheKeyGoesAtSignOutAndAKeyLeftBehindIsNotTheNextPersons() async throws {
        let keys = MemoryClosedKeys()
        try await start(.agent(id: "assistant", name: "Assistant"), closedKeys: keys)
        try await enter(device: true)
        await source.register(Self.madeUpAddress)
        XCTAssertNotNil(keys.read())
        await source.signOut()
        XCTAssertNil(keys.read(), "the key outlived its person's sign-out")
        // A key some earlier build left in the store is gone the moment a sign-in begins, whatever
        // comes of the sign-in: this link leads into another site and pairs nothing.
        try keys.keep(ClosedKey.made())
        let link = try XCTUnwrap(PairingLink(in: "https://elsewhere.example/#/join/made-up"))
        do {
            try await source.pair(with: link)
            XCTFail("a link into another site paired")
        } catch {}
        XCTAssertNil(keys.read(), "a key left behind met the next sign-in")
    }

    func testALinkThatLeadsIntoAnotherSiteIsRefusedWithTheNameOfTheSiteThisAppOpens() async throws {
        try await start()
        let secret = String(repeating: "ab", count: 48)
        // Another site, this computer on another port than the site's, and another site's link
        // that carries an address of this site inside it: none of them leads into this site.
        for (text, from) in [("https://elsewhere.example/#/w/ws-1?pair=\(secret)", "elsewhere.example"),
                             ("http://tilo.localhost:24520/#/w/ws-1?pair=\(secret)", "tilo.localhost:24520"),
                             ("HTTPS://elsewhere.example/?next=\(Self.site)/#/w/ws-1?pair=\(secret)", "elsewhere.example")] {
            let link = try XCTUnwrap(PairingLink(in: text), text)
            do {
                try await source.pair(with: link)
                XCTFail("paired with \(text)")
            } catch {
                // Each is a pairing link of another Tilo site: the refusal names that site by its
                // name and port, the site this app opens, and where a code for it is made.
                XCTAssertEqual(error as? SourceProblem, .refused("This code is from another Tilo site, \(from). This app is set up for "
                    + "\(Self.site). Open “Pair a new device” there."), text)
            }
        }
    }

    /// A person's server keeps one word for where a sub-agent works. Its header says it as a
    /// person reads it: their server itself, or the workspace's machine with the program at
    /// work there.
    func testWhereASubAgentWorksIsSaidInWordsAPersonReadsAndNotAsTheWordItsServerKeeps() async throws {
        try await start(.assistant)
        var listed: [SubAgent] = []
        let listening = Task { for await agents in self.source.subAgents() { listed = agents } }
        defer { listening.cancel() }
        try await enter(device: false, """
            window.byKind = true;
            window.pageAgents = [kept('reed', {name: 'Reed'}),
              kept('coder', {name: 'Usage drop', created_at: 1794900002000,
                sub: {role: 'Coder', stands: {$variant: 'working'}, coding: {harness: 'claude-code', harness_name: 'Claude Code'}}}),
              kept('early', {name: 'Sign-in change', created_at: 1794900001000,
                sub: {role: 'Coder', stands: {$variant: 'working'}, coding: {harness: '', harness_name: ''}}}),
              kept('reader', {name: 'Open requests', created_at: 1794900000000,
                sub: {role: 'Researcher', stands: {$variant: 'working'}, coding: null}})]
            """)
        try await until("her three sub-agents are listed") { listed.count == 3 }
        XCTAssertEqual(listed.map(\.title), ["Usage drop", "Sign-in change", "Open requests"])
        XCTAssertEqual(listed.map(\.location), [.codingSandbox, .codingSandbox, .server])
        let headers = listed.map { Wording().header($0) }
        XCTAssertTrue(headers[0].hasPrefix("Coder · Claude Code on the workspace's machine · started "), headers[0])
        XCTAssertTrue(headers[1].hasPrefix("Coder · the workspace's machine · started "), headers[1])
        XCTAssertTrue(headers[2].hasPrefix("Researcher · your Tilo server · started "), headers[2])
    }

    func testRosterFollowsTheAgentsOwnWindowProductsAndAllowedActions() async throws {
        try await start(.agent(id: "reed", name: "Reed"))
        var listed: [SubAgent] = []
        let listening = Task { for await agents in self.source.subAgents() { listed = agents } }
        defer { listening.cancel() }
        try await enter(device: true, """
            window.byKind = window.pageHasWholeAgents = true;
            const grant = (id, agent, workspace) => ({id, workspace, source:'asking', agent:{id:agent,name:agent},
              action:{provider:'so.tilo.files',kind:'file',action:'read'}, words:{action:'Read',on:'Notes',place:'Design'},
              sinceMs:1,usedTimes:0,takeBack:{provider:'so.tilo.assistant',resource:'assistant.asking',action:'take-back'}});
            window.agentPermissions = [grant('here','coder','ws-1'),grant('elsewhere','coder','ws-2'),grant('theirs','other','ws-1')];
            window.pageAgents = [kept('coder', {model:'sample/model', spend_limit_micros:3000000,
              sub:{started_by:'reed',conversation:'c_coder',task:'tasks.issues/issues/i_7',stands:'working',
              coding:{repository:'dev/app',directory:'dev/app.agents/coder',spent_micros:42000},
              produced:[{id:'pr',kind:'pull-request',label:'Fix signup',url:'https://git.example/app/pulls/7'},
                        {id:'file',kind:'file',label:'Changed file',at:{app:'so.tilo.files',document:'files',resource:'app.swift'}}]}}),
              kept('reader', {sub:{started_by:'coder',stands:'working'}}),
              kept('direct', {sub:{started_by:{person:ADA},stands:'working'}})];
            window.post({id:'win',author:{agent:'coder'},channel:'c_coder',text:'Editor',share:{ended:false},
              attachments:[{at:{app:'so.tilo.word-processor',record:'doc-7',reference:{label:'Edited document'}}}]});
            window.post({id:'other',author:{person:ADA},channel:'c_coder',text:'Another window',share:{ended:false},
              attachments:[{at:{app:'so.tilo.word-processor',record:'another'}}]})
            """)
        try await until("the shared window and allowance") {
            listed.contains { $0.id == "coder" && $0.live?.title == "Edited document" && !$0.permissions.isEmpty }
        }
        let agent = try XCTUnwrap(listed.first { $0.id == "coder" })
        XCTAssertEqual(agent.startedBy, .mainAgent)
        XCTAssertEqual(agent.modelName, "sample/model")
        XCTAssertEqual(agent.folder, "dev/app.agents/coder")
        XCTAssertEqual(agent.task, "i_7")
        XCTAssertEqual(agent.harnessSpentMicros, 42_000)
        XCTAssertEqual(agent.usageToday?.dailyLimitMicros, 3_000_000)
        XCTAssertEqual(agent.permissions, [.init(id: "here", action: "Read", on: "Notes", place: "Design")])
        XCTAssertEqual(agent.produced.map(\.id), ["pr", "file"])
        XCTAssertEqual(agent.produced.first?.url?.absoluteString, "https://git.example/app/pulls/7")
        XCTAssertEqual(agent.produced.last?.resource, "app.swift")
        let reader = try XCTUnwrap(listed.first { $0.id == "reader" })
        XCTAssertEqual(reader.startedBy, .agent(name: "coder"))
        XCTAssertTrue(Wording().header(reader).contains("by coder"))
        XCTAssertEqual(listed.first { $0.id == "direct" }?.startedBy, .person)
        XCTAssertNil(reader.modelName)
        XCTAssertNil(reader.usageToday)
        XCTAssertNil(reader.live)
        XCTAssertTrue(reader.permissions.isEmpty)
        try await run("window.messages[0].share.ended=true; window.agentPermissions=null; touch()")
        try await until("the ended share and refused permission list clear") {
            listed.contains { $0.id == "coder" && $0.live == nil && $0.permissions.isEmpty }
        }
    }

    func testDayZoneSignOutRaceWorkspaceSwitchAndCanonicalOrder() async throws {
        // Rejected day zone is sent once; signOut during held day read does not republish stale day; switchWorkspace clears day.
        try await start(); var seen = Supervision()
        var sub = Task { for await now in self.source.supervision() { seen = now } }; defer { sub.cancel() }
        try await enter(device: true, "window.rejectDayZone=true;window.day={zone:'',zoneBy:'device',workdays:0,quiet:[],focus:[],intro:{state:'done',atMs:1794900000000}};")
        try await until("day+model") { seen.day?.intro == .done && seen.model == "Model one" }
        try await source.choose("anthropic/m-2", for: .request); try await until("model two") { seen.model == "Model two" }
        let zoneCalls = try await page("return String((window.daySetZones ?? []).length)")
        XCTAssertEqual(zoneCalls, "1")

        sub.cancel(); try await start(); seen = Supervision()
        sub = Task { for await now in self.source.supervision() { seen = now } }
        try await enter(device: true, "window.holdDayRead=true;window.day={zone:'Europe/Berlin',zoneBy:'person',workdays:31,starts:540,ends:1020,quiet:[],focus:[],intro:{state:'done',atMs:1794900000000}};")
        try await until("held") { (try? await self.page("return String(typeof window.releaseDayRead === 'function')")) == "true" }
        await source.signOut(); try await run("window.releaseDayRead?.()"); try await Task.sleep(for: .milliseconds(250))
        XCTAssertNil(seen.day)

        sub.cancel(); try await start(); seen = Supervision()
        sub = Task { for await now in self.source.supervision() { seen = now } }
        try await enter(device: true, #"window.day={zone:'Europe/Berlin',zoneBy:'person',workdays:31,starts:540,ends:1020,quiet:[],focus:[],intro:{state:'done',atMs:1794900000000}};window.profiles={currentWorkspace:'ws-1',activeProfile:{id:'default',name:'Default',isDefault:true,createdAtMs:0,workspaceCount:2},profiles:[{id:'default',name:'Default',isDefault:true,createdAtMs:0,workspaceCount:2}],workspaces:[{id:'ws-1',name:'Home',isOwn:true,isCurrent:true,profileId:'default',profileName:'Default'},{id:'ws-2',name:'Studio',isOwn:false,isCurrent:false,profileId:'default',profileName:'Default'}]};"#)
        try await until("populated") { seen.day?.zone == "Europe/Berlin" && seen.workspaces == ["Home"] && seen.workspaceOptions.count == 2 }
        try await source.switchWorkspace("ws-2")
        try await until("switched") { seen.day == nil && seen.workspaces == ["Studio"] && seen.workspaceOptions.first(where: \.isCurrent)?.id == "ws-2" }
        XCTAssertEqual(asked.last?.absoluteString, "\(Self.site)/app/#/w/ws-2/so.tilo.chat")

        // say() emits .all on mid-list insertion and reorder.
        let (first, second, inserted) = (Item(id: "m1", at: Date(timeIntervalSince1970: 100), .message(Message(.person, "Hi"))),
                                         Item(id: "m2", at: Date(timeIntervalSince1970: 105), .message(Message(.assistant, "Hello"))),
                                         Item(id: "m1-card", at: Date(timeIntervalSince1970: 101), .reminder("Mid-list card")))
        source.say([first, second], in: .main, doubting: false); try await until("init") { self.changes.contains(.all([first, second])) }
        let n1 = changes.count
        source.say([first, inserted, second], in: .main, doubting: false); try await until("insert") { self.changes.dropFirst(n1).contains(.all([first, inserted, second])) }
        let n2 = changes.count
        source.say([first, second, inserted], in: .main, doubting: false); try await until("reorder") { self.changes.dropFirst(n2).contains(.all([first, second, inserted])) }
    }
}
#endif
