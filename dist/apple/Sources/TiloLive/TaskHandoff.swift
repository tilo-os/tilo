import Foundation

/// A return address for one task. Persist this reference, never the excerpt, to
/// reopen work from another conversation or from a different client.
public struct TaskHandoff: Sendable, Hashable, Codable {
    /// The identity and workspace reported by `TiloEngine.whose()` at capture time.
    public struct Scope: Sendable, Hashable, Codable {
        public let person, workspace: String

        public init(person: String, workspace: String) {
            self.person = person
            self.workspace = workspace
        }
    }

    public let scope: Scope
    /// The raw item id, including its document prefix, not an app path or a title.
    public let id: String

    public init(scope: Scope, id: String) {
        self.scope = scope
        self.id = id
    }

    /// Recent work is a list of references. Fetch a specific status to read
    /// the selected result under the person's current permissions.
    public struct Recent: Sendable, Equatable {
        public let task: TaskHandoff
        public let reviewOf: TaskHandoff?
        public let source, revision, anchor: String
        public let phase: Status.Phase

        private struct Row: Decodable {
            let task, source, revision, anchor: String
            let state: Status.Phase
            let review_of: String?
        }

        static func decode(_ value: JSON, scope: Scope, limit: Int) throws -> [Self] {
            guard let text = value.string,
                  let rows = try? JSONDecoder().decode([Row].self, from: Data(text.utf8)),
                  rows.count <= limit else { throw TiloEngine.Problem.noAnswer }
            return try rows.map { row in
                guard HandoffCall.rawID(row.task), row.review_of.map(HandoffCall.rawID) ?? true,
                      !row.source.isEmpty, !row.revision.isEmpty else { throw TiloEngine.Problem.noAnswer }
                return Self(task: TaskHandoff(scope: scope, id: row.task),
                            reviewOf: row.review_of.map { TaskHandoff(scope: scope, id: $0) },
                            source: row.source, revision: row.revision, anchor: row.anchor, phase: row.state)
            }
        }
    }

    /// Material explicitly selected by the person. The caller keeps the same
    /// submission UUID and input when retrying after a lost acknowledgment.
    public struct Submission: Sendable {
        public let scope: Scope
        public let submission: UUID
        public let agent, source, revision, anchor, snapshot: String
        public let goal: String?
        public let seconds: UInt32

        public init(scope: Scope, submission: UUID, agent: String, source: String, revision: String,
                    anchor: String = "", snapshot: String, goal: String? = nil, seconds: UInt32 = 0) {
            self.scope = scope
            self.submission = submission
            self.agent = agent
            self.source = source
            self.revision = revision
            self.anchor = anchor
            self.snapshot = snapshot
            self.goal = goal
            self.seconds = seconds
        }
    }

    public struct Status: Sendable, Equatable {
        public enum Phase: String, Sendable, Decodable {
            case offered, working, waiting, needsAnswer = "needs_answer", inReview = "in_review"
            case stopped, unassigned, cancelled, done
        }

        public let task: TaskHandoff
        public let source, revision, anchor: String
        public let phase: Phase
        public let generation, run, workerID, question, finding, stopped: String?
        public let workerPerson: String?
        public let independent: Bool
        public let workedMilliseconds, limitMilliseconds: UInt64?
        public let needsTime: Bool

        private struct Reading: Decodable {
            let task, source, revision, anchor: String
            let state: Phase
            let worker: JSON?
            let generation, run, question, finding, stopped: String?
            let worked_ms, limit_ms: UInt64?
            let needs_time, independent: Bool?
        }

        /// Tasks answers this read as JSON encoded in a Text value.
        init(task: TaskHandoff, value: JSON) throws {
            guard let text = value.string,
                  let read = try? JSONDecoder().decode(Reading.self, from: Data(text.utf8)),
                  read.task == task.id, !read.source.isEmpty, !read.revision.isEmpty else {
                throw TiloEngine.Problem.noAnswer
            }
            self.task = task
            source = read.source
            revision = read.revision
            anchor = read.anchor
            phase = read.state
            generation = read.generation
            run = read.run
            let agent = read.worker?["actor"]?["member"]?["agent"]
            workerID = agent?["id"]?.string
            workerPerson = agent?["person"]?.string
            independent = read.independent ?? false
            question = read.question
            finding = read.finding
            stopped = read.stopped
            workedMilliseconds = read.worked_ms
            limitMilliseconds = read.limit_ms
            needsTime = read.needs_time ?? false
            if phase == .working || phase == .needsAnswer || phase == .inReview {
                guard generation?.isEmpty == false, run?.isEmpty == false else { throw TiloEngine.Problem.noAnswer }
            }
            if phase == .needsAnswer, question?.isEmpty != false { throw TiloEngine.Problem.noAnswer }
            if phase == .inReview, finding?.isEmpty != false { throw TiloEngine.Problem.noAnswer }
        }
    }
}

/// Only the person's operations cross this bridge. Claiming and finishing a
/// worker session belong to the host, and never appear as native operations.
struct HandoffCall: Sendable {
    let scope: TaskHandoff.Scope
    let id: String?
    let action: String
    let arguments: [String: JSON]
    let invocation: UUID

    private init(scope: TaskHandoff.Scope, id: String?, action: String,
                 arguments: [String: JSON], invocation: UUID = UUID()) throws {
        guard Self.named(scope.person), Self.named(scope.workspace) else { throw TiloEngine.Problem.notOpen }
        if let id, !Self.rawID(id) { throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Invalid task reference.") }
        self.scope = scope
        self.id = id
        self.action = action
        self.arguments = arguments
        self.invocation = invocation
    }

    private static func named(_ text: String) -> Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    static func rawID(_ id: String) -> Bool {
        let parts = id.split(separator: "/", omittingEmptySubsequences: false)
        return parts.count == 2 && parts[0].hasPrefix("root-") &&
            parts.allSatisfy { !$0.isEmpty && $0 != "." && $0 != ".." } &&
            id.rangeOfCharacter(from: .whitespacesAndNewlines.union(.controlCharacters).union(CharacterSet(charactersIn: ":#\\"))) == nil
    }

    private static func worker(_ id: String, in scope: TaskHandoff.Scope) throws -> JSON {
        guard named(id) else { throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Choose an agent.") }
        return ["agent": ["id": .string(id), "person": .string(scope.person)]]
    }

    static func submit(_ input: TaskHandoff.Submission) throws -> Self {
        guard input.seconds <= 86_400 else {
            throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Use a time limit of at most one day.")
        }
        var args: [String: JSON] = [
            "submission": .string(input.submission.uuidString.lowercased()),
            "who": try worker(input.agent, in: input.scope), "independent": true,
            "source": .string(input.source), "revision": .string(input.revision),
            "anchor": .string(input.anchor), "snapshot": .string(input.snapshot)
        ]
        if let goal = input.goal { args["goal"] = .string(goal) }
        if input.seconds > 0 { args["seconds"] = .number(Double(input.seconds)) }
        return try Self(scope: input.scope, id: nil, action: "submit_assignment", arguments: args, invocation: input.submission)
    }

    static func status(_ task: TaskHandoff) throws -> Self {
        try Self(scope: task.scope, id: task.id, action: "assignment_status", arguments: [:])
    }

    static func recent(in scope: TaskHandoff.Scope, limit: Int, resultsOnly: Bool) throws -> Self {
        guard (1...50).contains(limit) else { throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Ask for one to fifty references.") }
        return try Self(scope: scope, id: nil, action: "recent_assignments",
                        arguments: ["limit": .number(Double(limit)), "results_only": .bool(resultsOnly)])
    }

    static func review(_ task: TaskHandoff, agent: String, question: String, submission: UUID) throws -> Self {
        try Self(scope: task.scope, id: task.id, action: "request_review", arguments: [
            "submission": .string(submission.uuidString.lowercased()), "who": try worker(agent, in: task.scope),
            "question": .string(question)
        ], invocation: submission)
    }

    static func answer(_ status: TaskHandoff.Status, answer: String) throws -> Self {
        try continuation(status, phases: [.needsAnswer], action: "answer_assignment", field: "answer", text: answer)
    }

    static func continueHandoff(_ status: TaskHandoff.Status, instruction: String) throws -> Self {
        guard let finding = status.finding, named(finding), instruction.unicodeScalars.count <= 4096 else {
            throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Choose a result and give an instruction of up to 4096 characters.")
        }
        return try continuation(status, phases: [.inReview], action: "continue_assignment", field: "instruction", text: instruction)
    }

    static func recover(_ status: TaskHandoff.Status, cause: String, extraSeconds: UInt32 = 0) throws -> Self {
        guard extraSeconds == 0 || (status.phase == .stopped && status.needsTime && extraSeconds <= 86400) else {
            throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Only add time to the draft that reached its limit.")
        }
        return try continuation(status, phases: [.working, .stopped], action: "recover_assignment", field: "cause",
                                text: cause, extraSeconds: extraSeconds)
    }

    private static func continuation(_ status: TaskHandoff.Status, phases: [TaskHandoff.Status.Phase],
                                     action: String, field: String, text: String, extraSeconds: UInt32 = 0) throws -> Self {
        guard phases.contains(status.phase), let generation = status.generation, named(generation),
              let run = status.run, named(run), named(text) else {
            throw TiloEngine.Problem.refused(code: "invalid_argument", reason: "Check this task and its current request.")
        }
        var args: [String: JSON] = ["generation": .string(generation), "run": .string(run), field: .string(text)]
        if extraSeconds > 0 { args["extra_seconds"] = .number(Double(extraSeconds)) }
        return try Self(scope: status.task.scope, id: status.task.id, action: action, arguments: args)
    }

    /// A replay returns the reference without a new `made` entry.
    func returnedTask(_ value: JSON) throws -> TaskHandoff {
        guard value["app"]?.string == "so.tilo.tasks", value["kind"]?.string == "tl.so.tilo.tasks.Task",
              let returned = value["id"]?.string, Self.rawID(returned), returned != id else {
            throw TiloEngine.Problem.noAnswer
        }
        return TaskHandoff(scope: scope, id: returned)
    }

    var wire: JSON {
        ["person": .string(scope.person), "workspace": .string(scope.workspace), "id": id.map(JSON.string) ?? .null,
         "action": .string(action), "arguments": .object(arguments), "invocation": .string(invocation.uuidString.lowercased())]
    }
}

extension TiloEngine {
    private func callHandoff(_ call: HandoffCall,
                             beforeDispatch: (@MainActor @Sendable () throws -> Void)? = nil) async throws -> JSON {
        let route = state
        guard case .open = route else { throw Problem.notOpen }
        try Task.checkCancellation()
        let result = try await ask("return globalThis.__tiloLive.handoff(given, request)", patience: .seconds(105),
                                   ["given": pass, "request": call.wire.any], beforeDispatch: beforeDispatch)
        try Task.checkCancellation()
        guard state == route else { throw Problem.notOpen }
        return try unwrapEnvelope(result, as: JSON.self)
    }

    /// A submission returns its task reference. Only a later status can say
    /// that a worker actually took the assignment.
    public func submitHandoff(_ input: TaskHandoff.Submission,
                              beforeDispatch: (@MainActor @Sendable () throws -> Void)? = nil) async throws -> TaskHandoff {
        let call = try HandoffCall.submit(input)
        return try call.returnedTask(await callHandoff(call, beforeDispatch: beforeDispatch))
    }

    public func handoffStatus(_ task: TaskHandoff) async throws -> TaskHandoff.Status {
        try TaskHandoff.Status(task: task, value: await callHandoff(.status(task)))
    }

    public func recentHandoffs(in scope: TaskHandoff.Scope, limit: Int = 12, resultsOnly: Bool = false) async throws -> [TaskHandoff.Recent] {
        let value = try await callHandoff(.recent(in: scope, limit: limit, resultsOnly: resultsOnly))
        return try TaskHandoff.Recent.decode(value, scope: scope, limit: limit)
    }

    public func requestReview(of task: TaskHandoff, by agent: String, question: String, submission: UUID) async throws -> TaskHandoff {
        let call = try HandoffCall.review(task, agent: agent, question: question, submission: submission)
        return try call.returnedTask(await callHandoff(call))
    }

    public func answerHandoff(_ status: TaskHandoff.Status, with answer: String,
                              beforeDispatch: (@MainActor @Sendable () throws -> Void)? = nil) async throws {
        _ = try await callHandoff(.answer(status, answer: answer), beforeDispatch: beforeDispatch)
    }

    /// Continue from the result the person reviewed. The next attempt belongs to the same task.
    public func continueHandoff(_ status: TaskHandoff.Status, instruction: String,
                                beforeDispatch: (@MainActor @Sendable () throws -> Void)? = nil) async throws {
        _ = try await callHandoff(.continueHandoff(status, instruction: instruction), beforeDispatch: beforeDispatch)
    }

    /// Only call for an explicit restart by the person. A lost network reply
    /// alone never authorizes replacing a worker.
    public func recoverAssignment(_ status: TaskHandoff.Status, cause: String, extraSeconds: UInt32 = 0) async throws {
        _ = try await callHandoff(.recover(status, cause: cause, extraSeconds: extraSeconds))
    }
}
