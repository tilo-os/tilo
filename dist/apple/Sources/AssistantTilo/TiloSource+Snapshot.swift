import AssistantCore
import Foundation
import TiloLive

struct SnapshotSession: Equatable, Sendable {
    let person, workspace, page: String
    let generation: Int
}

private struct Lookup: SnapshotValue {
    let route, query: String
    let limit: Int
}

private struct History: SnapshotValue {
    let observations: [SnapshotObservation]
}

private struct Checked: SnapshotValue {
    let state: String
    let agent: String?
}

extension TiloSource {
    public func snapshotOptions() async throws -> SnapshotOptions {
        try await options(in: snapshotSession())
    }

    public func snapshotContext(route: String, query: String, limit: Int,
                                validating: @escaping SnapshotValidation) async throws -> [SnapshotObservation] {
        let session = try snapshotSession()
        guard (1...6).contains(limit), query.utf8.count <= 512,
              !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { throw SnapshotError.invalidRequest }
        let current = try await options(in: session)
        guard current.route == route else { throw SnapshotError.routeChanged }
        let lookup = try protectedInput(Lookup(route: route, query: query, limit: limit))
        let result: History = try await snapshotCall(.context(lookup), in: session, validating: validating)
        try SnapshotChecks.history(result.observations, limit: limit)
        return result.observations
    }

    public func assessSnapshot(_ snapshot: SnapshotRequest,
                               validating: @escaping SnapshotValidation) async throws -> SnapshotAssessment {
        let session = try snapshotSession()
        try SnapshotChecks.input(snapshot)
        // Check again before handing the private field to this page. The host
        // also resolves and verifies the route when the assessment starts.
        let current = try await options(in: session)
        guard current.route == snapshot.route else { throw SnapshotError.routeChanged }
        guard snapshot.image == nil || current.vision else { throw SnapshotError.visionUnavailable }
        let input = try protectedInput(snapshot)
        let result: SnapshotAssessment = try await snapshotCall(.assess(input), in: session, validating: validating)
        try SnapshotChecks.answer(result, for: snapshot)
        return result
    }

    public func inspectSnapshot(_ review: SnapshotReview,
                                validating: @escaping SnapshotValidation) async throws -> SnapshotReview.Result {
        let session = try snapshotSession()
        let items = review.observations
        try SnapshotChecks.history(items, limit: 6)
        switch review.operation {
        case .recent where !items.isEmpty, .verify where items.isEmpty:
            throw SnapshotError.invalidRequest
        case .watch:
            guard items.count == 1, let first = items.first, ["assignment", "resource"].contains(first.kind),
                  first.reference?.hasPrefix("tl:") == true else { throw SnapshotError.invalidRequest }
        default: break
        }
        guard try await options(in: session).route == review.route else { throw SnapshotError.routeChanged }
        let action = SnapshotAction.context(try protectedInput(review))
        if review.operation == .recent {
            let result: History = try await snapshotCall(action, in: session, validating: validating)
            try SnapshotChecks.history(result.observations, limit: 6)
            guard validating() else { throw SnapshotError.sourcesChanged }
            return .recent(result.observations)
        }
        let result: Checked = try await snapshotCall(action, in: session, validating: validating)
        guard validating() else { throw SnapshotError.sourcesChanged }
        if let agent = result.agent {
            guard review.operation == .assignment, result.state == "current",
                  SnapshotChecks.safe(agent, bytes: 256, multiline: false),
                  assistant == nil || assistant == agent else { throw SnapshotError.invalidResponse }
            return .assignment(agent: agent)
        }
        switch result.state {
        case "current" where review.operation != .assignment: return .current
        case "changed": return .changed
        case "unavailable": return .unavailable
        default: throw SnapshotError.invalidResponse
        }
    }

    func snapshotSession() throws -> SnapshotSession {
        try Task.checkCancellation()
        guard case .open(let page) = engine.state else { throw SnapshotError.unavailable }
        guard let person, SnapshotChecks.isDigest(person.id.value) else { throw SnapshotError.denied }
        guard ownsSnapshot(person), let workspace = person.workspaceID else { throw SnapshotError.routeChanged }
        return SnapshotSession(person: person.id.value, workspace: workspace, page: page, generation: sessionGen)
    }

    func options(in session: SnapshotSession) async throws -> SnapshotOptions {
        let options: SnapshotOptions = try await snapshotCall(.options, in: session, validating: { true })
        try SnapshotChecks.options(options)
        return options
    }

    private func protectedInput(_ input: some Encodable) throws -> Protected {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.withoutEscapingSlashes]
        guard let data = try? encoder.encode(input) else { throw SnapshotError.invalidRequest }
        return Protected(String(decoding: data, as: UTF8.self))
    }

    private func snapshotCall<Result: Codable>(_ action: SnapshotAction, in session: SnapshotSession,
                                               validating: @escaping SnapshotValidation) async throws -> Result {
        var value: JSON
        do {
            value = try await engine.snapshot(action, person: session.person, workspace: session.workspace) { [weak self] in
                // The owner or a selected source can change while preflight is pending.
                // Recheck both on the main actor as WebKit is about to take the input.
                guard let self, try self.snapshotSession() == session else { throw SnapshotError.routeChanged }
                guard validating() else { throw SnapshotError.sourcesChanged }
            }
        } catch let error as SnapshotError {
            throw error
        } catch is CancellationError {
            throw CancellationError()
        } catch TiloEngine.Problem.refused(let code, _) {
            try Task.checkCancellation()
            throw snapshotFailure(code)
        } catch {
            try Task.checkCancellation()
            throw SnapshotError.unavailable
        }
        guard try snapshotSession() == session else { throw SnapshotError.routeChanged }
        // Hosts that predate the reviewable draft can still offer a next step.
        if Result.self == SnapshotAssessment.self, var fields = value.object,
           var next = fields["next"]?.object, next["draft"] == nil {
            next["draft"] = ""
            fields["next"] = .object(next)
            value = .object(fields)
        }
        // Codable ignores extra fields. Refuse a different shape, including
        // executable parameters, even if the fields we know would decode.
        guard let result = try? value.decode(Result.self), (try? JSON.encode(result)) == value else {
            throw SnapshotError.invalidResponse
        }
        return result
    }

    /// A provider error can include excerpts of the submitted text or image.
    /// Only translate known refusals. No host string leaves this boundary.
    private func snapshotFailure(_ code: String) -> any Error {
        switch code {
        case "cancelled": return CancellationError()
        case "unknown_action", "unknown_resource", "unknown_app": return SnapshotError.unsupported
        case "route_changed", "session_changed": return SnapshotError.routeChanged
        case "sources_changed", "stale_revision": return SnapshotError.sourcesChanged
        case "vision_unavailable": return SnapshotError.visionUnavailable
        case "invalid_image": return SnapshotError.invalidImage
        case "budget": return SnapshotError.budget
        case "invalid_response": return SnapshotError.invalidResponse
        case "invalid_argument", "invalid_arguments", "invalid_request": return SnapshotError.invalidRequest
        case "denied", "forbidden", "not_permitted", "signature_required", "not_admitted", "key_revoked":
            return SnapshotError.denied
        default: return SnapshotError.unavailable
        }
    }
}
