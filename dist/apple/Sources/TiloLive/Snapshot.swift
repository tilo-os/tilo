import Foundation
import WebKit

/// Snapshot input can only travel in the protected field of its own action.
/// The caller cannot choose an address or supply an invocation to cancel.
package enum SnapshotAction: Sendable {
    case options
    case context(Protected)
    case assess(Protected)

    var name: String {
        switch self {
        case .options: "snapshot-options"
        case .context: "snapshot-context"
        case .assess: "assess"
        }
    }

    var input: (field: String, value: Protected)? {
        switch self {
        case .options: nil
        case .context(let lookup): ("lookup", lookup)
        case .assess(let snapshot): ("snapshot", snapshot)
        }
    }
}

/// The token names a pending AbortController in this page alone. It never
/// goes to the host, which owns the actual invocation and its receipt.
struct SnapshotScope: Sendable {
    let person, workspace: String
    let token = UUID().uuidString
    let beforeDispatch: @MainActor @Sendable () throws -> Void
}

extension TiloEngine {
    package func snapshot(_ action: SnapshotAction, person: String, workspace: String,
                          beforeDispatch: @escaping @MainActor @Sendable () throws -> Void) async throws -> JSON {
        try Task.checkCancellation()
        let before = state
        guard case .open = before, !person.isEmpty, !workspace.isEmpty else { throw Problem.notOpen }
        let scope = SnapshotScope(person: person, workspace: workspace, beforeDispatch: beforeDispatch)
        let value = try await ask(.initiative, action.name, of: "proposals", protected: action.input,
                                  snapshot: scope, as: JSON.self)
        try Task.checkCancellation()
        guard state == before else { throw Problem.notOpen }
        return value
    }

    func abortSnapshot(_ token: String) {
        view.callAsyncJavaScript("globalThis.__tiloLive?.abortSnapshot(given, token)",
                                 arguments: ["given": pass, "token": token], in: nil, in: .page, completionHandler: nil)
    }
}
