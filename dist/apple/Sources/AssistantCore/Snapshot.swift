import Foundation

/// A snapshot and its answer live only in the current review. Keep the contents
/// out of diagnostics, including reflection on a surrounding array or draft.
public protocol SnapshotValue: Codable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {}

extension SnapshotValue {
    public var description: String { String(describing: Self.self) }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: [], displayStyle: .struct) }
}

public struct SnapshotOptions: SnapshotValue {
    /// Opaque binding to this person, workspace and model configuration.
    public var route: String
    public var model, destination: String
    public var vision: Bool

    public init(route: String, model: String, destination: String, vision: Bool) {
        self.route = route
        self.model = model
        self.destination = destination
        self.vision = vision
    }
}

public struct SnapshotObservation: SnapshotValue, Identifiable {
    public var id, kind, label, text: String
    public var partial: Bool
    /// Event time if known, independent of the time of capture.
    public var atMs: Int64?
    /// A citation only. Actions must use the source the person actually offered.
    public var reference: String?

    /// Only a live editor can offer a record for lookup. A title, a link
    /// in an excerpt or a saved package's primary screen is insufficient.
    package var savedRecord: String? {
        guard kind == "resource", id.hasPrefix("r_"), let reference,
              reference.utf8.count <= 512, OpenLink.accepts(reference: reference),
              reference.wholeMatch(of: /record:[a-z0-9][a-z0-9.-]+:root-[A-Za-z0-9_-]+\/[A-Za-z0-9_-]+/) != nil else { return nil }
        return "tl:" + reference.dropFirst("record:".count)
    }

    package var canRecheck: Bool {
        if id.hasPrefix("h_") { return true }
        switch kind {
        case "window", "nearby": return id != "image_text"
        case "resource": return savedRecord != nil
        case "conversation": return true
        default: return false
        }
    }

    public init(id: String, kind: String, label: String, text: String, partial: Bool = false,
                atMs: Int64? = nil, reference: String? = nil) {
        self.id = id
        self.kind = kind
        self.label = label
        self.text = text
        self.partial = partial
        self.atMs = atMs
        self.reference = reference
    }
}

public struct SnapshotImage: SnapshotValue, Identifiable {
    public var id, jpeg: String
    /// Dimensions of the reviewed JPEG. The frame and crop below use native pixels.
    public var width, height: Int
    public var originalWidth, originalHeight: Int
    public var x, y, cropWidth, cropHeight: Int

    public init(id: String, jpeg: String, width: Int, height: Int, originalWidth: Int, originalHeight: Int,
                x: Int, y: Int, cropWidth: Int, cropHeight: Int) {
        self.id = id
        self.jpeg = jpeg
        self.width = width
        self.height = height
        self.originalWidth = originalWidth
        self.originalHeight = originalHeight
        self.x = x
        self.y = y
        self.cropWidth = cropWidth
        self.cropHeight = cropHeight
    }
}

public struct SnapshotRequest: SnapshotValue {
    public var route: String
    public var observedAtMs: Int64
    public var request: String
    public var question: String?
    public var observations: [SnapshotObservation]
    public var image: SnapshotImage?

    public init(route: String, observedAtMs: Int64, request: String, observations: [SnapshotObservation],
                image: SnapshotImage? = nil, question: String? = nil) {
        self.route = route
        self.observedAtMs = observedAtMs
        self.request = request
        self.question = question
        self.observations = observations
        self.image = image
    }
}

public struct SnapshotAssessment: SnapshotValue {
    public var state: String
    public var evidence: [String]
    public var goals: [SnapshotGoal]
    public var missing: String
    public var next: SnapshotNextStep
    public var usedImage: Bool

    public init(state: String, evidence: [String], goals: [SnapshotGoal], missing: String,
                next: SnapshotNextStep, usedImage: Bool) {
        self.state = state
        self.evidence = evidence
        self.goals = goals
        self.missing = missing
        self.next = next
        self.usedImage = usedImage
    }
}

public struct SnapshotGoal: SnapshotValue {
    public var goal, gap: String
    public var evidence: [String]

    public init(goal: String, gap: String, evidence: [String]) {
        self.goal = goal
        self.gap = gap
        self.evidence = evidence
    }
}

/// A suggested step. A target can only identify material in this review.
public struct SnapshotNextStep: SnapshotValue {
    public var kind, summary, target, check: String
    /// Optional proposed text for local review, never a message to send.
    public var draft: String

    public init(kind: String, summary: String, target: String, check: String, draft: String = "") {
        self.kind = kind
        self.summary = summary
        self.target = target
        self.check = check
        self.draft = draft
    }

    private enum CodingKeys: String, CodingKey { case kind, summary, target, check, draft }

    public init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        kind = try fields.decode(String.self, forKey: .kind)
        summary = try fields.decode(String.self, forKey: .summary)
        target = try fields.decode(String.self, forKey: .target)
        check = try fields.decode(String.self, forKey: .check)
        draft = try fields.decodeIfPresent(String.self, forKey: .draft) ?? ""
    }
}

/// Never show the host's raw refusal or a decoder error for a private request.
public enum SnapshotError: Error, LocalizedError, Equatable, Sendable {
    case unsupported, denied, unavailable, invalidRequest, invalidResponse
    case routeChanged, sourcesChanged, visionUnavailable, invalidImage, budget, unconfirmedTask

    public var errorDescription: String? {
        switch self {
        case .unsupported: String(localized: "This workspace doesn’t support Continue my work yet.")
        case .denied: String(localized: "This account can’t use Continue my work here.")
        case .unavailable: String(localized: "The assistant couldn’t check your work. Try again.")
        case .invalidRequest: String(localized: "Check your request and the sources you selected.")
        case .invalidResponse: String(localized: "The assistant couldn’t verify its answer against your sources.")
        case .routeChanged: String(localized: "Review the workspace, model and destination again.")
        case .sourcesChanged: String(localized: "A source changed or is no longer available. Review your sources again.")
        case .visionUnavailable: String(localized: "Remove the image or choose a model that can read images.")
        case .invalidImage: String(localized: "Choose a smaller image or crop the area you want to share.")
        case .budget: String(localized: "The assistant has too little budget left to check your work.")
        case .unconfirmedTask: String(localized: "Tasks hasn’t confirmed this change. Check the task before trying again.")
        }
    }
}

/// A synchronous check of the review on the UI thread at the moment of dispatch.
public typealias SnapshotValidation = @MainActor @Sendable () -> Bool

extension AssistantSource {
    public func snapshotOptions() async throws -> SnapshotOptions { throw SnapshotError.unsupported }

    /// For fixed input without a live source. Views with mutable consent supply their own check.
    public func snapshotContext(route: String, query: String, limit: Int) async throws -> [SnapshotObservation] {
        try await snapshotContext(route: route, query: query, limit: limit, validating: { true })
    }
    public func assessSnapshot(_ snapshot: SnapshotRequest) async throws -> SnapshotAssessment {
        try await assessSnapshot(snapshot, validating: { true })
    }

    public func snapshotContext(route: String, query: String, limit: Int,
                                validating: @escaping SnapshotValidation) async throws -> [SnapshotObservation] {
        throw SnapshotError.unsupported
    }
    public func assessSnapshot(_ snapshot: SnapshotRequest,
                               validating: @escaping SnapshotValidation) async throws -> SnapshotAssessment {
        throw SnapshotError.unsupported
    }
}
