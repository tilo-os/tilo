import AssistantCore
import Foundation
import TiloLive

extension TiloSource {
    static func place(of sub: JSON) -> String {
        guard let coding = sub["coding"], !coding.isNull else { return AssistantWords.worksOnServer.said }
        let p = coding["harness_name"]?.string ?? ""; return p.isEmpty ? AssistantWords.worksOnMachine.said : AssistantWords.worksOnMachineWith.said(["program": p])
    }
    static func location(of sub: JSON) -> SubAgent.Location { (sub["coding"].map { !$0.isNull } ?? false) ? .codingSandbox : .server }

    public nonisolated func subAgents() -> AsyncStream<[SubAgent]> { agents.stream() }
    public nonisolated func tasks() -> AsyncStream<[AssistantTask]> { taskList.stream() }
    public nonisolated func proposals() -> AsyncStream<[ProposedTask]> { proposalList.stream() }
    public nonisolated func automations() -> AsyncStream<[Automation]> { automationList.stream() }

    public func startSubAgent(job: String) async throws {
        guard let channel = feeds[.main]?.conversation else { throw noAssistant }
        do {
            try await taken {
                guard let messages = try await self.engine.chatMessagesResource() else { throw TiloEngine.Problem.notOpen }
                try await self.engine.invoke("ask-agent", on: messages, ["text": .string(job), "channel": .string(channel), "cause": ["kind": "sub-agent", "label": "Start a sub-agent", "key": .string(UUID().uuidString)]])
            }
        } catch SourceProblem.refused { try await send(Draft(text: "Start a sub-agent for this job: \(job)"), to: .main) }
    }
    public func stop(_ subAgent: SubAgent.ID) async throws { try await taken { try await self.engine.invoke("stop-sub-agent", on: "chat.agent", ["agent": .string(subAgent.value)]) } }

    func readTasks() async {
        guard case .open = engine.state, let assistant else { return }
        guard !readsTasks else { tasksWanted = true; return }; readsTasks = true; defer { readsTasks = false }
        repeat {
            tasksWanted = false
            do {
                let rows = try await readIssues(givenTo: assistant); guard self.assistant == assistant else { return }
                let listed = TiloTasks.listed(rows); taskList.set(listed); tasksAgain.settle(); syncActiveTasksPolling(for: listed)
            } catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { taskList.set([]); tasksAgain.settle() }
            catch TiloEngine.Problem.refused(let code, _) where code == "action_unavailable" {}
            catch TiloEngine.Problem.notOpen { tasksAgain.settle() }
            catch { tasksAgain.later(first: firstPause) { [weak self] in await self?.readTasks() } }
        } while tasksWanted
    }

    private func syncActiveTasksPolling(for listed: [AssistantTask]) {
        guard listed.contains(where: \.isActivelyWorking) else { activeTasksPoll?.cancel(); activeTasksPoll = nil; return }
        guard activeTasksPoll == nil else { return }; let gen = sessionGen
        activeTasksPoll = Task { [weak self] in
            defer { self?.activeTasksPoll = nil }
            for _ in 0..<180 {
                try? await Task.sleep(for: .seconds(4)); guard !Task.isCancelled, let self, gen == self.sessionGen, case .open = self.engine.state else { return }
                await self.readTasks(); if !self.taskList.now.contains(where: \.isActivelyWorking) { return }
            }
        }
    }

    private func scheduleRefresh(_ delays: [Duration], _ op: @escaping @MainActor (TiloSource) async -> Void) {
        let gen = sessionGen
        Task { [weak self] in for d in delays { try? await Task.sleep(for: d); guard let self, gen == self.sessionGen, case .open = self.engine.state else { return }; await op(self) } }
    }
    private func scheduleTaskSessionRefresh() { scheduleRefresh([.milliseconds(1500), .seconds(4)]) { await $0.readTasks() } }

    private func readIssues(givenTo agent: String, includeDetail: Bool = false) async throws -> [JSON] {
        let fields = ["title", "number", "status", "assigned_by", "parent", "work", "priority", "labels"] + (includeDetail ? ["body", "comments"] : [])
        var rows: [JSON] = [], cursor: JSON?
        for _ in 0..<50 {
            var asked: [String: JSON] = ["where": ["assignee": .string("agent:\(agent)")], "fields": .array(fields.map(JSON.string)), "pageSize": 200]
            if let cursor { asked["cursor"] = cursor }
            let page: JSON
            do { page = try await engine.askTracker("read", asked) }
            catch TiloEngine.Problem.refused(let code, _) where code == "invalid_argument" || code == "invalid_arguments" { return try await engine.issues(givenTo: agent) }
            guard let listed = page["issues"]?.array else { throw TiloEngine.Problem.noAnswer }
            rows += listed.map { $0.row(of: "tasks.issues/issues") }
            guard let next = page["nextCursor"], !next.isNull else { return rows }; cursor = next
        }
        return rows
    }

    public func addTask(_ title: String) async throws {
        let wanted = title.trimmingCharacters(in: .whitespacesAndNewlines); guard !wanted.isEmpty else { return }
        guard let assistant else { throw noAssistant }
        do { try await engine.giveIssue(wanted, to: assistant) }
        catch TiloEngine.Problem.refused(let code, let reason) {
            throw SourceProblem.refused(Self.offersNone(code) ? "Tilo keeps no tasks for your assistant in this workspace yet" : (reason.isEmpty || reason == code ? "Tilo could not file that task just now" : reason))
        }
        await readTasks(); scheduleTaskSessionRefresh()
    }

    public func readTaskDetail(_ id: AssistantTask.ID) async throws -> TaskDetail {
        let fb = taskList.now.first { $0.id == id }
        let makeFB: (AssistantTask) -> TaskDetail = { TaskDetail(id: $0.id, title: $0.title, number: $0.number, state: $0.state, note: $0.note, workingSince: $0.workingSince) }
        guard let assistant else { if let fb { return makeFB(fb) }; throw noAssistant }
        if let rows = try? await readIssues(givenTo: assistant, includeDetail: true), let row = rows.first(where: { $0["item"]?.string?.split(separator: "/").last.map(String.init) == id.value }) {
            return TiloTasks.detail(id: id, from: row, fallbackTask: fb)
        }
        if let fb { return makeFB(fb) }; throw SourceProblem.refused("Could not load details for this task right now")
    }

    public func setTaskStatus(_ id: AssistantTask.ID, status: String) async throws {
        try await taken { try await self.engine.askTracker("place", ["issue": .string(id.value), "status": .string(status)]) }; await readTasks()
    }
    public func commentOnTask(_ id: AssistantTask.ID, text: String) async throws {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines); guard !t.isEmpty else { return }
        try await taken { try await self.engine.askTracker("comment", ["issue": .string(id.value), "text": .string(t)]) }; await readTasks(); scheduleTaskSessionRefresh()
    }

    func readProposals() async {
        guard !proposalsRefused, case .open = engine.state, assistant != nil else { return }
        guard !readsProposals else { proposalsWanted = true; return }; readsProposals = true; defer { readsProposals = false }
        repeat {
            proposalsWanted = false; let gen = sessionGen
            do {
                let listed = try await engine.initiativeProposals(); guard gen == sessionGen, case .open = engine.state else { return }
                proposalList.set(listed.proposals.filter { $0.state == .proposed }.map {
                    ProposedTask(id: .init($0.id), kind: $0.kind, title: $0.title, why: $0.why, issueID: $0.task?.issue, isEvent: $0.hasEvent, proposedAt: Date(timeIntervalSince1970: Double($0.proposedAtMs) / 1000))
                })
            } catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { if gen == sessionGen { proposalsRefused = true; proposalList.set([]) } } catch {}
        } while proposalsWanted
    }

    public func acceptProposals(_ ids: [ProposedTask.ID]) async throws {
        guard !ids.isEmpty else { return }; try await taken { for id in ids { _ = try await self.engine.acceptProposal(id.value) } }
        engine.expectChanges(for: .seconds(30)); await readProposals(); await readTasks(); await readEvents(); scheduleTaskSessionRefresh()
    }
    public func declineProposal(_ id: ProposedTask.ID) async throws { try await taken { _ = try await self.engine.declineProposal(id.value) }; await readProposals(); await readTasks() }
    public func requestProposalsNow() async throws {
        try await taken { _ = try await self.engine.lookRoundNow() }; engine.expectChanges(for: .seconds(45)); await readProposals(); await readTasks()
        scheduleRefresh([.seconds(2), .seconds(5), .seconds(10)]) { await $0.readProposals(); await $0.readTasks() }
    }

    func take(events listed: [JSON]) {
        cards.take(listed); automationList.set(cards.automations); sayCards()
        if feeds[.main]?.held.contains(where: { if case .brief(let b) = $0.content { b.begins == nil } else { false } }) == true { Task { [weak self] in await self?.look() } }
    }
    func readEvents() async { guard case .open = engine.state, let listed = try? await engine.ask(.events, "list", of: "events")["events"]?.array else { return }; take(events: listed) }
    private func sayCards() {
        guard var feed = feeds[.main], feed.told else { return }; let now = cards.carded(feed.held); guard now != feed.held else { return }
        feed.held = now; feeds[.main] = feed; feed.listeners.values.forEach { $0.yield(.all(now)) }
    }

    func answer(event: Automation.ID, with choice: Choice.ID) async throws {
        defer { automationList.set(cards.automations); sayCards() }; let named: [String: JSON] = ["event": .string(event.value)]
        switch choice.value {
        case EventCards.show:
            if let listed = try await takenValue({ try await self.engine.ask(.events, "list", of: "events")["events"]?.array })?.flatMap({ $0 }) { cards.take(listed) }
            guard cards.show(event) else { throw SourceProblem.refused("This event is gone") }
        case EventCards.ask:
            guard let permits = cards.permits(of: event) else { throw SourceProblem.refused("This event is gone") }
            try await taken { for rule in permits { self.cards.take(event: try await self.engine.ask(.events, "withdraw-permission", of: "events", named.merging(["rule": rule]) { _, n in n })) } }
            cards.asked(event)
        case EventCards.undo:
            let remain = try await takenValue { try await self.engine.ask(.events, "remove", of: "events", named) } ?? .null
            cards.undid(event); if let listed = remain["events"]?.array { cards.take(listed) }
        default: throw SourceProblem.refused("This is not one of the answers")
        }
    }

    public func setUpEvent(name: String, when: String, instruction: String) async throws { try await taken { try await self.engine.setUpEvent(name: name, when: when, instruction: instruction) }; await survey(.server) }
    public func setOn(_ on: Bool, for automation: Automation.ID) async throws { try await taken { try await self.engine.ask(.events, on ? "resume" : "pause", of: "events", ["event": .string(automation.value)]) }; await survey(.server) }
}
