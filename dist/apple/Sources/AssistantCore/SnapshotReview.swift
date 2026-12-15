import Foundation

/// Never a general resource query. Only previously returned host observations
/// can be reopened. Recent work has no input from a window or conversation.
public struct SnapshotReview: SnapshotValue {
    public enum Operation: String, Codable, Sendable {
        case recent, verify, watch, assignment
    }

    public let route: String
    public let operation: Operation
    public let observations: [SnapshotObservation]

    public init(route: String, operation: Operation, observations: [SnapshotObservation] = []) {
        self.route = route
        self.operation = operation
        self.observations = observations
    }

    public enum Result: Sendable, Equatable {
        case recent([SnapshotObservation])
        case current
        case changed
        case unavailable
        case assignment(agent: String)
    }
}

/// The complete text the person agreed to keep in Tasks. No access to the
/// underlying sources travels with it. An uncertain reply keeps the same id.
public struct SnapshotAssignment: SnapshotValue, Identifiable {
    public let id: UUID
    public let agent, goal, brief: String
    public static let seconds = 90

    public init(id: UUID = UUID(), agent: String, goal: String, brief: String) {
        self.id = id
        self.agent = agent
        self.goal = goal
        self.brief = brief
    }
}

/// A presentation of an independently read Tasks receipt. The binding
/// identifies the exact question or finding, including the worker's attempt.
public struct SnapshotTask: SnapshotValue, Identifiable {
    public let id, binding, status: String
    public let detail: String?
    public enum Reply: String, Codable, Sendable { case answer, revise }
    public let reply: Reply?

    public init(id: String, binding: String, status: String, detail: String? = nil, reply: Reply? = nil) {
        self.id = id
        self.binding = binding
        self.status = status
        self.detail = detail
        self.reply = reply
    }

    public enum Action: Sendable {
        case submit(SnapshotAssignment, history: [SnapshotObservation])
        case status(id: String)
        case reply(SnapshotTask, text: String)
    }
}

extension AssistantSource {
    public func inspectSnapshot(_ review: SnapshotReview,
                                validating: @escaping SnapshotValidation) async throws -> SnapshotReview.Result {
        throw SnapshotError.unsupported
    }

    public func snapshotTask(_ action: SnapshotTask.Action, route: String,
                             validating: @escaping SnapshotValidation) async throws -> SnapshotTask {
        throw SnapshotError.unsupported
    }
}
