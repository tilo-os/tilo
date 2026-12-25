import AssistantCore
import Foundation

extension AssistantModel {
    public func start() {
        guard listeners.isEmpty else { return }
        follow(source.session()) { $0.take($1) }; follow(source.setup()) { $0.take(setup: $1); $0.keepSnapshot() }
        follow(source.reach()) { $0.take($1); $0.keepSnapshot() }; follow(source.pairingEnded()) { $0.take(ended: $1) }
        follow(source.pairingEndedDetails()) { $0.endedDetails = $1 }
        follow(source.threads()) { model, threads in
            guard model.person != nil else { return }
            for thread in threads {
                model.threads[thread.id] = thread
                model.listen(.thread(thread.id))
            }
        }
        follow(source.subAgents()) { m, agents in m.subAgents = agents; for a in agents { m.listen(.subAgent(a.id)) }; m.keepSnapshot() }
        follow(source.tasks()) { $0.tasks = $1; $0.keepSnapshot() }; follow(source.proposals()) { $0.applyProposals($1) }
        follow(source.automations()) { $0.automations = $1; $0.keepSnapshot() }
        follow(source.supervision()) { m, sup in m.supervision = sup; if m.person != nil, m.pairingHandoff == .waitingForSupervision { m.pairingHandoff = .awaitingIntro }; m.refreshPairingHandoff() }
        follow(source.macContext()) { $0.macContext = $1; $0.refreshPairingHandoff() }
        follow(source.sinceLeft()) { $0.sinceLeft = $1 }
        follow(source.joinStops()) { $0.joinStops = $1 }; follow(source.joinApproved()) { $0.joinApproved = $1 }
        follow(source.pageLook()) { $0.look = $1; $0.keepSnapshot() }; follow(source.liveTitles()) { $0.retitle(mountKey: $1.0, title: $1.1) }
        listen(.main)
    }

    public func prime() async {
        func first<V: Sendable>(_ s: AsyncStream<V>) async -> V? { for await v in s { return v }; return nil }
        if let s = await first(source.session()) { take(s) }
        take(setup: await first(source.setup()) ?? .unknown); reach = await first(source.reach()) ?? .unknown
        if let e = await first(source.pairingEnded()) { take(ended: e) }; if let d = await first(source.pairingEndedDetails()) { endedDetails = d }
        subAgents = await first(source.subAgents()) ?? []; tasks = await first(source.tasks()) ?? []
        applyProposals(await first(source.proposals()) ?? []); automations = await first(source.automations()) ?? []
        supervision = await first(source.supervision()) ?? Supervision(); macContext = await first(source.macContext()) ?? .unsupported
        if person != nil, pairingHandoff == .waitingForSupervision { pairingHandoff = .awaitingIntro }
        sinceLeft = await first(source.sinceLeft()) ?? nil; joinStops = await first(source.joinStops()) ?? false
        joinApproved = await first(source.joinApproved()) ?? nil; look = await first(source.pageLook()) ?? nil
        for chat in [Chat.main] + subAgents.map({ Chat.subAgent($0.id) }) {
            if let change = await first(source.conversation(chat)) { var c = conversations[chat] ?? Conversation(); c.apply(change); conversations[chat] = c }
        }
        refreshPairingHandoff(); keepSnapshot()
    }

    private func take(ended why: String?) { if let why { problem = why } else if problem == endedSaid { problem = nil }; endedSaid = why }

    private func take(_ stands: Session) {
        let nextPerson: Person? = if case .signedIn(let next) = stands { next } else { nil }
        if let current = person, !current.continuesSession(with: nextPerson) {
            #if os(macOS)
            openedTask.clear()
            #endif
            // A reset can be followed by the same person re-pairing the workspace.
            // Keep their typed main draft through that flow, never a quote, file or queued send.
            let words = stands == .reset ? drafts[.main]?.text : nil
            clearChatSession()
            if let words, !words.isEmpty {
                resetDraftOwner = current
                drafts[.main] = Draft(text: words)
            }
        }
        if let resetDraftOwner, nextPerson != nil || stands == .signedOut {
            if !resetDraftOwner.continuesSession(with: nextPerson) { drafts[.main] = nil }
            self.resetDraftOwner = nil
        }
        switch stands {
        case .asked(let ask): pairingSaid = Array(ask.said.prefix(2))
        case .signedOut:
            if case .signedIn = session { pendingOpen = nil; supervision = Supervision() }
            pairingHandoff = .idle; isLinkingProvider = false; isChoosingModel = false; clearProposals(); pairingSaid = []; liveTitlesByMountKey = [:]
        case .signedIn(let p):
            if let prev = session, case .signedIn = prev {} else if session != nil, setup != .ready || day?.intro == .notStarted { pairingHandoff = .waitingForSupervision }
            pairingSaid = []; if let kept = snapshotPerson, kept != p.id { putAwaySnapshot() }
        case .reset:
            pendingOpen = nil; pairingHandoff = .idle; isLinkingProvider = false; isChoosingModel = false; clearProposals(); pairingSaid = []
            putAwayStage(); openLiveTabs = []; liveTitlesByMountKey = [:]; supervision = Supervision(); place = .chat(.main); keyStep = nil; openReplies = [:]; readingReplies = nil
        case .pairing, .confirming: break
        }
        session = stands; refreshPairingHandoff(); if case .signedIn = stands, let target = pendingOpen { open(target) }
        guard let words = handed else { return }
        switch stands { case .signedOut, .reset: handed = nil; pair(with: words); case .asked, .pairing, .confirming: handed = nil; case .signedIn: if reach != .unknown { handed = nil } }
    }

    private func take(_ reach: Reach) {
        self.reach = reach
        if reach != .unknown, person != nil, setup != .unknown { standsFromSnapshot = false }
        if reach != .unknown, person != nil { handed = nil }
    }
    private func follow<V: Sendable>(_ stream: AsyncStream<V>, _ take: @escaping (AssistantModel, V) -> Void) { listeners.append(Task { [weak self] in for await v in stream { guard let self else { return }; take(self, v) } }) }
    func listen(_ chat: Chat) { guard chats[chat] == nil else { return }; let s = source.conversation(chat); chats[chat] = Task { [weak self] in for await c in s { guard let self else { return }; self.take(c, in: chat) } } }

    private func take(_ change: ConversationChange, in chat: Chat) {
        var conv = conversations[chat] ?? Conversation(); let known = conv.isLoaded, wasFromSnapshot = standsFromSnapshot, before = conv.items
        var sending = sent[chat] ?? [], matchedServerIDs: Set<Item.ID> = []
        switch change {
        case .all:
            standsFromSnapshot = false; conv.apply(change)
            let r = Sent.reconcile(sending, against: conv.items); sending = r.remaining; matchedServerIDs = r.matchedServerIDs
            if !sending.isEmpty { conv.apply(.added(sending.map(\.item))) }
        case .added(let new) where !sending.isEmpty:
            let direct = Sent.reconcile(sending, against: new); sending = direct.remaining; matchedServerIDs = direct.matchedServerIDs
            for pair in direct.matchedPairs { conv.replace(pair.local, with: pair.server) }
            let unmatched = new.filter { !direct.matchedServerIDs.contains($0.id) }; if !unmatched.isEmpty { conv.apply(.added(unmatched)) }
            if !sending.isEmpty {
                let sec = Sent.reconcile(sending, against: conv.items); sending = sec.remaining; matchedServerIDs.formUnion(sec.matchedServerIDs)
                for id in sec.matchedLocalIDs { conv.apply(.removed(id)) }
            }
        default: conv.apply(change)
        }
        sent[chat] = sending.isEmpty ? nil : sending; conversations[chat] = conv
        if chat == .main {
            refreshPairingHandoff()
            switch change {
            case .all(let all) where all.contains(where: { $0.message?.turn != nil }): break
            case .changed(let piece) where piece.message?.turn != nil: break
            case .all, .added, .changed, .removed: keepSnapshot(); default: break
            }
        }
        let replacedAdded: [Item] = if known, !wasFromSnapshot, !before.isEmpty, case .all(let all) = change {
            all.filter { !Set(before.map(\.id)).contains($0.id) && !$0.id.value.hasPrefix(Sent.prefix) && !matchedServerIDs.contains($0.id) }
        } else { [] }
        switch change {
        case .answering(true): turnBegan(in: chat)
        case .added(let new) where !new.allSatisfy(Self.isOwnMessage): turnBegan(in: chat)
        case .changed(let piece) where !Self.isOwnMessage(piece): turnBegan(in: chat)
        case .all where !replacedAdded.isEmpty && !replacedAdded.allSatisfy(Self.isOwnMessage): turnBegan(in: chat)
        default: break
        }
        guard known else { return }; for thing in change.live { freshen(thing) }
        switch change {
        case .added(let new): for item in new where !item.id.value.hasPrefix(Sent.prefix) && !matchedServerIDs.contains(item.id) { told?(item, chat) }
        case .all where !replacedAdded.isEmpty: for item in replacedAdded { told?(item, chat) }
        case .changed(let item):
            let held = before.first { $0.id == item.id }, was = held.flatMap { NoticePlan.notice(for: $0, in: chat)?.kind }, now = NoticePlan.notice(for: item, in: chat)
            if now != nil, was == nil || (was == .quiet && now?.interrupts == true) { told?(item, chat) }
            else if let held, now?.interrupts == true, item.raised > held.raised { told?(item, chat) }
            else if let held, now?.kind != .quiet, item.waits || held.offers.isEmpty, item.offers != held.offers { offered?(item, chat) }
            else { settled?(item, chat) }
        default: break
        }
    }

    var recentThreads: [AssistantThread] {
        let dated = threads.values.map { ($0, conversation(.thread($0.id)).items.last?.at ?? .distantPast) }
        return dated.sorted { $0.1 == $1.1 ? $0.0.id.value < $1.0.id.value : $0.1 > $1.1 }.map(\.0)
    }

    public func conversation(_ chat: Chat) -> Conversation { conversations[chat] ?? Conversation() }
    public func isWriting(_ chat: Chat) -> Bool { conversation(chat).isAnswering }
    public var person: Person? { if case .signedIn(let p) = session { p } else { nil } }
    public var chat: Chat? { if case .chat(let c) = place { c } else { nil } }
    public func subAgent(_ id: SubAgent.ID) -> SubAgent? { subAgents.first { $0.id == id } }
    public var activeSubAgents: [SubAgent] { subAgents.filter { $0.state == .working || $0.state == .needsYou } }
    public var prioritizedActiveSubAgents: [SubAgent] { activeSubAgents.filter { $0.state == .needsYou } + activeSubAgents.filter { $0.state == .working } }
    public var subAgentsNeedingYou: Int { subAgents.filter { $0.state == .needsYou }.count }
    public func nextActiveSubAgent(after current: SubAgent.ID? = nil) -> SubAgent? {
        let list = prioritizedActiveSubAgents; guard !list.isEmpty else { return nil }
        guard let current, let i = list.firstIndex(where: { $0.id == current }) else { return list.first }
        return list.count > 1 ? list[(i + 1) % list.count] : nil
    }
    public func steeringGuidance(for chat: Chat) -> String? {
        guard case .subAgent(let id) = chat, let agent = subAgent(id) else { return nil }
        return switch agent.state { case .working: "Steer this sub-agent while it works…"; case .needsYou: "Needs your input — reply below to guide this sub-agent…"; default: nil }
    }
    public func canSteerMidFlight(in chat: Chat) -> Bool { guard case .subAgent(let id) = chat, let a = subAgent(id) else { return false }; return a.state == .working || a.state == .needsYou }
    public func focusComposer() { fieldCalls += 1 }
    public func steer(subAgent id: SubAgent.ID, with note: String) {
        guard !note.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        let chat = Chat.subAgent(id); var d = drafts[chat] ?? Draft(text: ""); d.text = note; drafts[chat] = d; send(in: chat)
    }
    public func subAgentStripPlan(in chat: Chat) -> SubAgentStripPlan {
        let current: SubAgent.ID? = if case .subAgent(let id) = chat { id } else { nil }, ordered = prioritizedActiveSubAgents
        let groupPill: SubAgentStripPlan.GroupPill? = if ordered.count >= 2, let target = nextActiveSubAgent(after: current) ?? ordered.first {
            .init(count: ordered.count, needsYouCount: ordered.filter { $0.state == .needsYou }.count, workingCount: ordered.filter { $0.state == .working }.count, target: target.id)
        } else { nil }
        return SubAgentStripPlan(groupPill: groupPill, entries: ordered.map { .init(agent: $0, badge: SubAgentStatusBadge(state: $0.state), isWriting: isWriting(.subAgent($0.id)), isSelected: current == $0.id) })
    }
    public func tasks(_ state: AssistantTask.State) -> [AssistantTask] {
        guard state == .upNext, !proposals.isEmpty else { return tasks.filter { $0.state == state } }
        let proposedIDs = Set(proposals.flatMap { [$0.issueID, $0.trackerTaskID].compactMap { $0?.isEmpty == false ? $0 : nil } })
        return tasks.filter { $0.state == .upNext && !proposedIDs.contains($0.id.value) }
    }
    public var waiting: Int { tasks.filter { $0.state == .readyForReview || $0.state == .needsInput }.count + proposals.count }
    public var showsPanel: Bool {
        get { place == .chat(.main) ? showsPanelInMain : showsPanelElsewhere }
        set {
            #if os(macOS)
            if !newValue { openedTask.clear() }
            #endif
            if place == .chat(.main) { showsPanelInMain = newValue }
            else { showsPanelElsewhere = newValue }
        }
    }
    public func open(_ chat: Chat) { listen(chat); place = .chat(chat) }
    public func show(_ item: Item.ID, in chat: Chat = .main) { open(chat); shownItem = item }
    public func showTasks(_ tab: PanelTab = .active) {
        #if os(macOS)
        openedTask.clear()
        putAwayStage()
        if chat != .main { open(.main) }
        #endif
        panelTab = tab
        showsPanel = true
    }
    public func begin(_ words: String) { open(.main); var d = drafts[.main] ?? Draft(text: ""); if d.text.isEmpty { d.text = words }; drafts[.main] = d; fieldCalls += 1 }
    public func reply(to piece: Item.ID, saying words: String, part: String? = nil, in chat: Chat? = nil) {
        if let chat { open(chat) }; guard case .chat(let chat) = place else { return }
        var d = drafts[chat] ?? Draft(text: ""); d.answers = Answered(piece, words: part ?? words, isPart: part != nil, span: part.map { Answered.span(of: $0, in: words) })
        drafts[chat] = d; fieldCalls += 1
    }
}
