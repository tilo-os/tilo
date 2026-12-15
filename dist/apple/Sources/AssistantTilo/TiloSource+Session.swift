import AssistantClosed
import AssistantCore
import Foundation
import ShellCore
import TiloLive

extension TiloSource {
    public nonisolated func session() -> AsyncStream<Session> { sessions.stream() }
    public nonisolated func reach() -> AsyncStream<Reach> { reaches.stream() }
    public nonisolated func pairingEnded() -> AsyncStream<String?> { endings.stream() }
    public nonisolated func pairingEndedDetails() -> AsyncStream<String?> { endingDetails.stream() }
    public nonisolated func joinApproved() -> AsyncStream<Date?> { approvals.stream() }
    public nonisolated func pageLook() -> AsyncStream<Look?> { pageLooks.stream() }
    public nonisolated func joinStops() -> AsyncStream<Bool> { joins.stream() }
    public nonisolated func setup() -> AsyncStream<Setup> { setups.stream() }
    public nonisolated func liveTitles() -> AsyncStream<(String, String)> {
        let engine = engine
        return AsyncStream(bufferingPolicy: .bufferingNewest(32)) { cont in
            let task = Task { @MainActor in for await u in engine.liveTitles() { cont.yield(u) }; cont.finish() }
            cont.onTermination = { _ in task.cancel() }
        }
    }

    func ownsSnapshot(_ owner: Person) -> Bool {
        guard !starts, !finds, !wasReset, !joins.now, let workspace = owner.workspaceID, !workspace.isEmpty,
              workspace == person?.workspaceID, owner.id == person?.id, me == owner.id.value,
              case .open(let route) = engine.state, route == heldIn,
              let path = EngineAddress.workspace(of: route) else { return false }
        return path == "/me" ? standsInOwn : path.split(separator: "/").last.map(String.init) == workspace
    }

    #if os(macOS)
    public func activeDocument(_ reference: String, inWindow number: Int, owner: Person) -> ActiveDocument? {
        guard ownsSnapshot(owner), OpenLink.accepts(reference: reference),
              let shown = stage.activeDocument(reference, inWindow: number),
              !shown.reference.hasSuffix(":" + OpenLink.primaryRecord),
              OpenLink.accepts(reference: shown.reference) else { return nil }
        return ActiveDocument(identity: shown.identity, reference: shown.reference, atMs: shown.atMs)
    }

    public func snapshotMessages(in chat: Chat, owner: Person) -> (session: Int, items: [Item])? {
        guard ownsSnapshot(owner), let feed = feeds[chat], feed.told, feed.emptySince == nil,
              let channel = feed.conversation, !channel.isEmpty else { return nil }
        if case .thread(let id) = chat, channel != id.value || threadReferences[id] == nil { return nil }
        return (sessionGen, Array(feed.held.suffix(24)))
    }
    #endif

    private func reopenSavedRoute(requireApproval: Bool) {
        guard person == nil, !requireApproval || approved != nil else { return }
        endings.set(nil); endingDetails.set(nil)
        if let route = defaults.string(forKey: Self.routeKey) ?? approved?.route { try? engine.open(route: route) }
        tell()
    }
    public func goOn() async { reopenSavedRoute(requireApproval: true) }
    public func startOver() async { reopenSavedRoute(requireApproval: false) }

    public func standsInFront(_ now: Bool) {
        let wasAway = away; away = !now
        guard now, wasAway, person != nil, let route = heldIn else { return }
        if case .open = engine.state { return }; if case .arriving = engine.state { return }
        try? engine.open(route: route); tell()
    }

    public func pair(with link: PairingLink) async throws {
        forgetClosedKey(); endings.set(nil); endingDetails.set(nil)
        do {
            soughtOwn = false; try engine.pair(with: link.url)
            pairsNow = true; ownRoute = nil; chosenWorkspaceRoute = nil; standsInOwn = false; heldIn = nil
            defaults.removeObject(forKey: Self.routeKey); defaults.removeObject(forKey: Self.chosenWorkspaceKey); forgetApproval()
        } catch {
            let site = engine.settings.origin
            guard let from = EngineAddress.pairingElsewhere(link.url, of: engine.settings) else { throw SourceProblem.refused(AssistantWords.pairsNothing.said(["site": site])) }
            throw SourceProblem.refused(AssistantWords.codeFromElsewhere.said(["from": from, "site": site]))
        }
    }

    public func answerPairing(goOn: Bool) async { await engine.answerPairing(goOn: goOn) }
    public func signOut() async { let forgets = person != nil && closedKeys != nil; mark(reset: false); forget(); if forgets { engine.leaveForgettingAddress() } else { engine.leave() }; tell() }
    private func lost() { mark(reset: wasReset || person != nil || defaults.string(forKey: Self.routeKey) != nil || approved != nil); forget(); engine.leave(); tell() }
    private func mark(reset: Bool) { wasReset = reset; if reset { defaults.set(true, forKey: Self.resetKey) } else { defaults.removeObject(forKey: Self.resetKey) } }

    func clearWorkspaceState() {
        sessionGen += 1; assistant = nil; recipient = nil
        threadList.set([])
        threadReferences.removeAll()
        threadMount = false
        dayRefused = false; profilesRefused = false; iMessageRefused = false; proposalsRefused = false
        agentsRefused = 0; keepsNothingLearned = false; learnedInChat = []
        for chat in Array(feeds.keys) { feeds[chat]?.conversation = nil; say([], in: chat, doubting: false) }
        agents.set([]); taskList.set([]); proposalList.set([]); automationList.set([])
    }

    private func forget() {
        pairsNow = false; endings.set(nil); endingDetails.set(nil)
        address = nil; activityStartAddress = nil; activityAddresses = [:]; connectedPasswordManager = nil
        handing.settle(); forgetClosedKey()
        [Self.routeKey, Self.chosenWorkspaceKey, Self.personKey].forEach { defaults.removeObject(forKey: $0) }
        forgetApproval(); naming?.cancel(); naming = nil
        person = nil; me = nil; soughtOwn = false; ownRoute = nil; chosenWorkspaceRoute = nil; standsInOwn = false; heldIn = nil; sentRecently = nil
        providerSetup = .unknown; setups.set(.unknown); connected = Connected()
        toldByMessage = [:]; latestToldByID = [:]; toldPieces = [:]; toldOffered = [:]; toldShown = [:]
        toldSince = nil; since.set(nil); toldUpTo = 0; toldRead = false; toldFresh = false; toldWanted = false; toldRefused = false
        serverAgain.settle(); sinceAgain.settle(); findingAgain.settle(); tasksAgain.settle()
        activeTasksPoll?.cancel(); activeTasksPoll = nil; unheard = [:]; hearing.settle(); rejectedDayZone = nil
        #if os(macOS)
        macContextCoordinator?.handleSignedOut()
        #elseif os(iOS)
        phoneContextCoordinator?.handleSignedOut()
        #endif
        clearWorkspaceState(); supervisionNow.set(Supervision())
    }

    var sessionNow: Session {
        switch engine.state {
        case .open, .arriving: person.map(Session.signedIn) ?? .pairing
        case .asking(let a): .asked(PairingAsk(heading: a.heading, said: a.said, go: a.go, stop: a.stop, site: engine.settings.origin))
        case .pairing(let code): code.isEmpty ? .pairing : .confirming(code: code)
        case .away, .refused, .failed, .gone: person.map(Session.signedIn) ?? (wasReset ? .reset : .signedOut)
        }
    }

    private func tell() { sessions.set(sessionNow); sayReach() }
    func sayReach() {
        switch engine.state {
        case .open: reaches.set(.reachable); joins.set(false)
        case .refused, .failed: reaches.set(.unreachable); joins.set(person != nil && engine.joinStops)
        case .away, .gone: reaches.set(.unknown); joins.set(false)
        case .arriving, .asking, .pairing: break
        }
        endWaits()
    }
    private func endWaits() { let w = waitingIn; waitingIn = []; w.forEach { $0.resume() } }
    func tried() async { while reaches.now == .unknown, startedOver { await withCheckedContinuation { waitingIn.append($0) } } }
    func found() async { while recipient == nil, reaches.now != .unreachable, finds || startedOver { await withCheckedContinuation { waitingIn.append($0) } } }

    private func sayEnding(_ state: TiloEngine.State) {
        switch state {
        case .open: pairsNow = false; endings.set(nil); endingDetails.set(nil)
        case .refused(let why), .failed(let why):
            guard pairsNow || approved != nil, person == nil else { return }
            endingDetails.set(why.isEmpty || engine.stopDetails.isEmpty ? nil : engine.stopDetails); endings.set(why.isEmpty ? nil : why)
        default: break
        }
    }
    func sayEndingDetails() {
        guard pairsNow || approved != nil, person == nil else { return }
        switch engine.state { case .refused, .failed: endingDetails.set(engine.stopDetails.isEmpty ? nil : engine.stopDetails); default: break }
    }
    private func keepApproval() {
        guard pairsNow, person == nil, approved == nil, let route = engine.letInto else { return }
        let at = Date(); approved = (route, at); defaults.set([route, String(at.timeIntervalSinceReferenceDate)], forKey: Self.approvedKey); approvals.set(at)
    }
    private func forgetApproval() { approved = nil; defaults.removeObject(forKey: Self.approvedKey); approvals.set(nil) }

    func stood(_ state: TiloEngine.State) async {
        if case .gone = state { lost(); return }
        keepApproval(); sayEnding(state); if case .open = state, mainChat == .assistant { setups.set(.findingAssistant) }; sayReach()
        if case .open(let route) = state {
            if wasReset { mark(reset: false) }
            if let ws = EngineAddress.workspace(of: route) { defaults.set(ws, forKey: Self.routeKey); heldIn = route }
            await arrived(at: route)
        }
        tell()
    }

    private func arrived(at route: String) async {
        var root: String?, activeWorkspaceID: String?
        finds = true; starts = true; defer { finds = false; endWaits() }; agentsRefused = 0
        if let whose = try? await engine.whose() {
            root = whose.person; activeWorkspaceID = whose.workspace
            if livesInOwn, chosenWorkspaceRoute == nil {
                if ownRoute == nil { ownRoute = await ownAsked(of: whose.person) }
                if !soughtOwn, let ownRoute { soughtOwn = true; if EngineAddress.isElsewhere(route, than: ownRoute) { try? engine.open(route: ownRoute); return } }
            }
        }
        standsInOwn = ownRoute.map { !EngineAddress.isElsewhere(route, than: $0) } ?? false
        let read = (try? await engine.view.callAsyncJavaScript(Self.whoAndWhere, arguments: [:], in: nil, contentWorld: .page) as? String).flatMap(JSON.init(text:))
        if let root = root ?? read?["person"]?.string {
            me = root; let ws = read?["workspace"]?.string ?? "", row = try? await ownRow(of: root)
            // The session supplies the bare ID. A page without the host bridge supplies
            // a route instead, with an optional host, as in EngineAddress.isElsewhere.
            let routedID = EngineAddress.workspace(of: route).flatMap { path in
                path == "/me" ? nil : path.split(separator: "/").last.map(String.init)
            }
            take(row: row, of: root, in: ws, workspaceID: activeWorkspaceID ?? routedID)
            if row == nil { nameLater(root, in: ws) }
        }
        tell()
        switch mainChat {
        case .conversation(let id, let name): feeds[.main, default: Feed()].conversation = id; recipient = ChatRecipient(.conversation, id: id, name: name)
        case .agent(let id, let name): assistant = id; feeds[.main, default: Feed()].conversation = me.map { direct($0, id) }; recipient = ChatRecipient(.agent, id: id, name: name)
        case .assistant: await findAssistant()
        }
        finds = false; endWaits()
        toldRefused = false; dayRefused = false; profilesRefused = false; iMessageRefused = false; proposalsRefused = false
        await readToldOnce(); for chat in Array(feeds.keys) { feeds[chat]?.told = false }; await look()
        if let until = sentRecently, ContinuousClock.now < until { engine.expectChanges(for: ContinuousClock.now.duration(to: until)) }
        await survey(.everything); starts = false
        if case .open = engine.state {
            if mainChat == .assistant, assistant == nil { if setups.now == .findingAssistant, !finding { setups.set(.unknown) } } else { saySetup() }
        }
        toldWanted = true; followTold(); await handAddress()
        if case .open = engine.state { await readThreads() }
        let wsID = activeWorkspaceID ?? EngineAddress.workspace(of: route) ?? ""
        #if os(macOS)
        macContextCoordinator?.handleSignedIn(personID: me ?? "", workspaceID: wsID)
        #elseif os(iOS)
        phoneContextCoordinator?.handleSignedIn(personID: me ?? "", workspaceID: wsID)
        #endif
    }

    private func ownAsked(of root: String) async -> String? {
        let first = person == nil; if first { person = Person(id: .init(root), name: "", workspace: ""); tell() }
        guard mainChat == .assistant, assistant == nil else { return (try? await engine.ownWorkspace())?.route }
        setups.set(.findingAssistant)
        let slow: Task<Void, Never>? = first ? Task { [weak self, patience = makingAfter] in
            try? await Task.sleep(for: patience); guard !Task.isCancelled, let self, self.setups.now == .findingAssistant else { return }
            self.setups.set(.makingWorkspace)
        } : nil
        let own = (try? await engine.ownWorkspace())?.route; slow?.cancel()
        if setups.now == .makingWorkspace { setups.set(.findingAssistant) }
        return own
    }

    private static let whoAndWhere = #"let p=null;try{const k=JSON.parse(localStorage.getItem('tilo-host-memberships')??'{}');const a=Array.isArray(k)?k:Object.values(k);p=(a.find(e=>e?.workspace&&location.hash.includes(e.workspace))??a.find(e=>e?.userPublicKey))?.userPublicKey??null;}catch{}return JSON.stringify({person:p,workspace:globalThis.tiloMount?.state?.()?.workspaceName??''});"#

    private func take(row: JSON?, of root: String, in workspace: String, workspaceID: String?) {
        namesKinds = row?["id"]?.string == nil
        let known = Person(id: .init(root), name: row?["name"]?.string ?? person?.name ?? "",
                           workspace: workspace, workspaceID: workspaceID)
        person = known; defaults.set([root, known.name, known.workspace], forKey: Self.personKey); forgetApproval()
    }

    private func nameLater(_ root: String, in workspace: String) {
        naming?.cancel()
        naming = Task { [weak self] in
            guard let self, let row = try? await self.engine.whenPublished(within: .seconds(10), { try await self.ownRow(of: root) }), !Task.isCancelled, self.me == root else { return }
            let named = self.namesKinds; self.take(row: row, of: root, in: workspace, workspaceID: self.person?.workspaceID); self.tell(); guard named != self.namesKinds else { return }
            switch self.mainChat {
            case .agent(let id, _): self.feeds[.main]?.conversation = self.direct(root, id)
            case .assistant: if let a = self.assistant { self.feeds[.main]?.conversation = self.direct(root, a) }
            case .conversation: break
            }
            self.feeds[.main]?.told = false; await self.look()
        }
    }

    private func ownRow(of root: String) async throws -> JSON {
        if let row = try? await engine.read("chat.workspace/people/\(root)") { return row }
        let rows = Set(try await engine.actions().compactMap { $0["resource_kind"]?.string == "chat.workspace.people" && $0["address"]?["action"]?.string == "read" ? $0["address"]?["resource"]?.string : nil })
        for r in rows.sorted().prefix(64) { if let row = try? await engine.read(r), ChatMember(row["id"])?.id == root { return row } }
        throw TiloEngine.Problem.refused(code: "unknown_action", reason: "Chat has not published this person yet")
    }

    func agentsInPage() async -> [JSON]? {
        guard agentsRefused < 8 else { return nil }
        guard let listed = try? await engine.read("chat.agent") else { agentsRefused += 1; return nil }
        agentsRefused = 0; var read: [JSON] = []
        for entry in listed["agents"]?.array ?? [] {
            let row = entry.row(of: "chat.agent/agents")
            if row["id"]?.string != nil, ChatMember(row["keeper"]) != nil { read.append(row) }
            else if let item = row["item"]?.string, let agent = try? await engine.read(item) { read.append(agent) }
        }
        return read
    }

    private func agentsOnServer() async throws -> [JSON] {
        let unread = TiloEngine.Problem.refused(code: "unavailable", reason: "The server did not say the workspace's agents whole")
        var read: [JSON] = [], cursor: JSON?
        for _ in 0..<20 {
            let listed = try await engine.askAgents("read", cursor.map { ["cursor": $0] } ?? [:])
            if let named = listed["agents"]?.object {
                for (id, agent) in named.sorted(by: { $0.key < $1.key }) { guard var w = agent.object else { throw unread }; if w["id"] == nil { w["id"] = .string(id) }; read.append(.object(w)) }
            } else if let rows = listed["agents"]?.array {
                for row in rows.map({ $0.row(of: "chat.agent/agents") }) {
                    if !(row["keeper"]?.isNull ?? true), row["id"]?.string != nil { read.append(row) }
                    else if let id = row["item"]?.string?.split(separator: "/").last.map(String.init) ?? row["id"]?.string, let a = try? await engine.askAgents("read", agent: id), a["id"]?.string != nil { read.append(a) }
                    else { throw unread }
                }
            } else { throw NothingInIt() }
            guard let next = listed["nextCursor"], !next.isNull else { return read }; cursor = next
        }
        throw unread
    }

    private func agentsWhenOffered() async throws -> [JSON] {
        let end = ContinuousClock.now.advanced(by: .seconds(3))
        while true {
            do { return try await engine.whenPublished(within: .seconds(6)) { try await self.agentsOnServer() } }
            catch let problem as TiloEngine.Problem {
                guard case .refused(code: "unavailable", reason: _) = problem, ContinuousClock.now < end, case .open = engine.state, (try? await engine.whose()) == nil else { throw problem }
                _ = await engine.nextChange(within: .milliseconds(500))
            }
        }
    }

    static func assistant(among all: [JSON], of person: String) -> JSON? { assistants(among: all, of: person).first }
    private static func assistants(among all: [JSON], of person: String) -> [JSON] {
        all.filter { ChatMember($0["keeper"])?.id == person && ($0["mcp_client"]?.isNull ?? true) && ($0["sub"]?.isNull ?? true) && variant($0["state"]) == "active" && $0["id"]?.string != nil }
            .sorted { let m = ($0["created_at"]?.number ?? 0, $1["created_at"]?.number ?? 0); return m.0 == m.1 ? ($0["id"]?.string ?? "") < ($1["id"]?.string ?? "") : m.0 < m.1 }
    }

    static let answeredByServer = "on_host"
    private static let answersFor = "set-agent-on-host", assistantName = "Assistant"
    private static let agentsNotOffered = "This Tilo does not let an app find or make your assistant yet"
    private static let notAnswered = "Tilo did not answer while your assistant was being set up"
    private static let notInOwn = "Your assistant lives in your own workspace, and this Tilo did not say which one that is"
    struct NothingInIt: Error {}

    private func haveServerAnswer(for agent: String) async throws { _ = try await askedAgain { try await self.engine.askAgents(Self.answersFor, ["agent": .string(agent), Self.answeredByServer: true]) } }
    private func askedAgain<Value: Sendable>(_ ask: @MainActor () async throws -> Value) async throws -> Value {
        var pause = firstPause, left = setupAsks
        while true {
            do { return try await ask() }
            catch TiloEngine.Problem.noAnswer where left > 1 {}
            catch TiloEngine.Problem.refused(let code, _) where left > 1 && Self.notServedYet(code) {}
            catch is NothingInIt where left > 1 {}
            catch is NothingInIt { throw TiloEngine.Problem.refused(code: "unavailable", reason: "The server did not say the workspace's agents whole") }
            left -= 1; try? await Task.sleep(for: pause); pause = min(pause * 2, .seconds(60))
            guard case .open = engine.state else { throw TiloEngine.Problem.notOpen }
        }
    }
    private static func isTwin(_ agent: JSON) -> Bool { agent["name"]?.string == assistantName && agent[answeredByServer]?.bool != true }

    private func findAssistant(quietly: Bool = false) async {
        feeds[.main, default: Feed()].conversation = nil; recipient = nil; assistant = nil; guard let me, !finding else { return }
        finding = true; defer { finding = false }; if !quietly { setups.set(.findingAssistant) }
        do {
            var all = try await askedAgain { try await self.agentsWhenOffered() }, finished: String?
            if Self.assistant(among: all, of: me) == nil {
                if livesInOwn, chosenWorkspaceRoute == nil, !standsInOwn, ownRoute == nil, case .open(let route) = engine.state,
                   let own = try? await engine.whenPublished(within: .seconds(4), { try await self.engine.ownWorkspace() }) {
                    ownRoute = own.route; if EngineAddress.isElsewhere(route, than: own.route) { soughtOwn = true; try? engine.open(route: own.route); return }; standsInOwn = true
                }
                guard !livesInOwn || standsInOwn || chosenWorkspaceRoute != nil else { guard case .open = engine.state else { return }; setups.set(.noAssistant(Self.notInOwn)); if ownRoute == nil { findLater() }; return }
                setups.set(.makingAssistant); do { try await engine.askAgents("create-agent", ["name": .string(Self.assistantName)]) } catch TiloEngine.Problem.noAnswer {}
                var made: String?
                for _ in 0..<8 where made == nil {
                    if let now = try? await agentsOnServer(), let found = Self.assistant(among: now, of: me)?["id"]?.string { all = now; made = found }
                    else { _ = await engine.nextChange(within: .milliseconds(700)) }
                }
                guard let made else { throw TiloEngine.Problem.noAnswer }
                try await haveServerAnswer(for: made); finished = made
                for twin in Self.assistants(among: all, of: me).dropFirst() where Self.isTwin(twin) { if let id = twin["id"]?.string { _ = try? await engine.askAgents("retire-agent", ["agent": .string(id)]) } }
            }
            if let found = Self.assistant(among: all, of: me) {
                if let id = found["id"]?.string, id != finished, Self.isTwin(found), !livesInOwn || standsInOwn || chosenWorkspaceRoute != nil { try? await haveServerAnswer(for: id) }
                take(found, of: me); return
            }
        } catch TiloEngine.Problem.refused(let code, _) where Self.notServedYet(code) {
            guard case .open = engine.state else { return }; setups.set(.noAssistant(Self.notAnswered)); findLater(); return
        } catch TiloEngine.Problem.refused(let code, let reason) where code != "unavailable" && code != "unknown_action" {
            setups.set(.noAssistant(reason.isEmpty ? code : reason)); return
        } catch TiloEngine.Problem.refused {
        } catch { guard case .open = engine.state else { return }; setups.set(.noAssistant(Self.notAnswered)); findLater(); return }
        if let all = await agentsInPage(), let found = Self.assistant(among: all, of: me) { take(found, of: me); return }
        guard case .open = engine.state else { return }; setups.set(.noAssistant(Self.agentsNotOffered))
    }

    private var startedOver: Bool { if case .arriving = engine.state { true } else { false } }
    private func findLater() {
        findingAgain.later(first: findingPause) { [weak self] in
            guard let self, case .open = self.engine.state, self.mainChat == .assistant, self.assistant == nil else { return }
            await self.findAssistant(quietly: true); guard self.assistant != nil else { return }
            for chat in Array(self.feeds.keys) { self.feeds[chat]?.told = false }; await self.look(); await self.survey(.everything)
        }
    }
    func take(_ found: JSON, of me: String) {
        guard let id = found["id"]?.string else { return }
        findingAgain.settle(); assistant = id; feeds[.main, default: Feed()].conversation = direct(me, id)
        recipient = ChatRecipient(.agent, id: id, name: found["name"]?.string ?? id); saySetup()
    }
    func saySetup() { if (mainChat == .assistant && assistant == nil) || (starts && providerSetup == .unknown) { return }; setups.set(providerSetup) }
    public func makeAssistant() async throws {
        guard case .open = engine.state else { throw person == nil ? SourceProblem.signedOut : SourceProblem.unreachable }
        guard mainChat == .assistant else { return }
        await findAssistant(); for chat in Array(feeds.keys) { feeds[chat]?.told = false }; await look(); await survey(.everything)
    }
    private func direct(_ person: String, _ agent: String) -> String { ChatConversation.direct([ChatMember(namesKinds ? .person : nil, id: person), ChatMember(namesKinds ? .agent : nil, id: agent)]) }
}
