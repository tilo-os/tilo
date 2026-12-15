import AssistantCore
import CryptoKit
import Foundation
import TiloLive

private let reviewSource = "assistant.review"

/// Length-delimited values. Neither a source address nor an assessment can
/// serve as a task id or a worker receipt.
private func binding(_ fields: [String?]) throws -> String {
    let data = try JSONEncoder().encode(fields)
    return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

private extension TaskHandoff.Status {
    func projection() throws -> SnapshotTask {
        let label: String
        switch phase {
        case .offered: label = String(localized: "Assigned · Waiting for the assistant")
        case .working: label = String(localized: "Working in Tasks")
        case .waiting: label = String(localized: "Waiting on a condition")
        case .needsAnswer: label = String(localized: "Your assistant has a question")
        case .inReview: label = String(localized: "Ready for your review")
        case .stopped: label = String(localized: "Stopped · Review in Tasks")
        case .unassigned: label = String(localized: "Unassigned")
        case .cancelled: label = String(localized: "Cancelled")
        case .done: label = String(localized: "Marked complete in Tasks")
        }
        let text = phase == .needsAnswer ? question : phase == .stopped ? stopped : finding
        let detail = text.flatMap { SnapshotChecks.safe($0, bytes: 8192) ? $0 : nil }
        let canReply = independent && detail != nil && source == reviewSource && SnapshotChecks.isDigest(revision)
            && limitMilliseconds == UInt64(SnapshotAssignment.seconds) * 1_000
            && workerID == anchor && workerPerson == task.scope.person && !needsTime
        let reply: SnapshotTask.Reply? = canReply ? (phase == .needsAnswer ? .answer : phase == .inReview ? .revise : nil) : nil
        let version = try binding([task.scope.person, task.scope.workspace, task.id, source, revision, anchor,
                                   phase.rawValue, generation, run, workerID, workerPerson, question, finding,
                                   limitMilliseconds.map(String.init), String(independent)])
        return SnapshotTask(id: task.id, binding: version, status: label, detail: detail, reply: reply)
    }
}

extension TiloSource {
    /// Ask Tasks for its own references and receipt. No assistant-generated
    /// target is ever used to construct an action. A retry of an uncertain
    /// write uses the same invocation and material, including the time limit.
    public func snapshotTask(_ action: SnapshotTask.Action, route: String,
                             validating: @escaping SnapshotValidation) async throws -> SnapshotTask {
        let session = try snapshotSession()
        let scope = TaskHandoff.Scope(person: session.person, workspace: session.workspace)
        let check: @MainActor @Sendable () throws -> Void = { [weak self] in
            guard let self, try self.snapshotSession() == session else { throw SnapshotError.routeChanged }
            guard validating() else { throw SnapshotError.sourcesChanged }
        }
        do {
            try check()
            guard try await options(in: session).route == route else { throw SnapshotError.routeChanged }
            try check()
            let mine = try await engine.recentHandoffs(in: scope, limit: 50)
            try check()
            let receipt: TaskHandoff.Status
            switch action {
            case .submit(let assignment, let history):
                guard SnapshotChecks.safe(assignment.goal, bytes: 1_024),
                      SnapshotChecks.safe(assignment.brief, bytes: 12_288),
                      SnapshotChecks.safe(assignment.agent, bytes: 256, multiline: false) else {
                    throw SnapshotError.invalidRequest
                }
                // Equal wording is not evidence that two windows or projects
                // are the same work. Only host-issued revisions can link a
                // new panel to a previous submission.
                let subject = history.isEmpty ? assignment.id.uuidString : history.map(\.id).sorted().joined(separator: ",")
                let revision = try binding([subject, assignment.agent, assignment.goal, assignment.brief])
                let task: TaskHandoff
                if let existing = mine.first(where: { $0.source == reviewSource && $0.anchor == assignment.agent &&
                    $0.revision == revision && $0.reviewOf == nil }) {
                    task = existing.task
                } else {
                    try await checkAssignment(assignment.agent, route: route, history: history, validating: validating)
                    try check()
                    task = try await engine.submitHandoff(.init(scope: scope, submission: assignment.id,
                        agent: assignment.agent, source: reviewSource, revision: revision, anchor: assignment.agent,
                        snapshot: assignment.brief, goal: assignment.goal, seconds: UInt32(SnapshotAssignment.seconds)),
                        beforeDispatch: check)
                }
                try check()
                receipt = try await engine.handoffStatus(task)
                guard receipt.task.scope == scope, receipt.independent, receipt.source == reviewSource,
                      receipt.limitMilliseconds == UInt64(SnapshotAssignment.seconds) * 1_000,
                      receipt.revision == revision, receipt.anchor == assignment.agent,
                      receipt.workerID == assignment.agent, receipt.workerPerson == session.person else {
                    throw SnapshotError.unconfirmedTask
                }
            case .status(let id):
                receipt = try await readReceipt(id, in: mine)
            case .reply(let shown, let text):
                guard let reply = shown.reply, SnapshotChecks.safe(text, bytes: 4_096) else {
                    throw SnapshotError.invalidRequest
                }
                let current = try await readReceipt(shown.id, in: mine)
                try check()
                guard try current.projection() == shown else { throw SnapshotError.sourcesChanged }
                try await checkAssignment(current.anchor, route: route, history: [], validating: validating)
                try check()
                switch reply {
                case .answer: try await engine.answerHandoff(current, with: text, beforeDispatch: check)
                case .revise: try await engine.continueHandoff(current, instruction: text, beforeDispatch: check)
                }
                try check()
                receipt = try await engine.handoffStatus(current.task)
                guard receipt.independent, receipt.workerID == current.workerID, receipt.workerPerson == session.person,
                      receipt.limitMilliseconds == current.limitMilliseconds,
                      receipt.source == current.source, receipt.revision == current.revision, receipt.anchor == current.anchor,
                      receipt.generation != current.generation || (reply == .answer && receipt.phase == .waiting) else {
                    throw SnapshotError.unconfirmedTask
                }
            }
            try check()
            return try receipt.projection()
        } catch let error as SnapshotError {
            throw error
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            try Task.checkCancellation()
            if case .status = action { throw SnapshotError.unavailable }
            throw SnapshotError.unconfirmedTask
        }
    }

    private func readReceipt(_ id: String, in mine: [TaskHandoff.Recent]) async throws -> TaskHandoff.Status {
        guard let row = mine.first(where: { $0.task.id == id }) else { throw SnapshotError.sourcesChanged }
        let receipt = try await engine.handoffStatus(row.task)
        guard receipt.source == row.source, receipt.revision == row.revision, receipt.anchor == row.anchor else {
            throw SnapshotError.sourcesChanged
        }
        return receipt
    }

    private func checkAssignment(_ agent: String, route: String, history: [SnapshotObservation],
                                 validating: @escaping SnapshotValidation) async throws {
        let review = SnapshotReview(route: route, operation: .assignment, observations: history)
        let result = try await inspectSnapshot(review, validating: validating)
        if result == .changed { throw SnapshotError.sourcesChanged }
        guard result == .assignment(agent: agent) else { throw SnapshotError.denied }
    }
}
