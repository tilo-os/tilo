#if os(macOS)
import AssistantCore
import Foundation
import TiloLive

extension MacMailConnectItem {
    // Neither a server sentence nor an echoed request belongs in a setup row.
    static func mailProblem(_ error: Error, fallback: AssistantWords) -> AssistantWords {
        switch error {
        case TiloEngine.Problem.refused("not_permitted", _): .macMailDenied
        case TiloEngine.Problem.refused("unknown_action", _): .macMailUnavailable
        default: fallback
        }
    }

    @MainActor
    func connect(using engine: TiloEngine, password: Secret, isCurrent: () -> Bool) async throws -> Self {
        guard status == .needsPassword, !password.isEmpty, isCurrent() else { throw CancellationError() }
        var item = self
        item.error = nil
        var submitted = false
        do {
            if incomingHost.isEmpty || outgoingHost.isEmpty {
                let servers = try await engine.discoverMailServers(address: address)
                guard isCurrent() else { throw CancellationError() }
                guard servers.ownSignIn == nil else {
                    item.status = .failed
                    item.error = AssistantWords.macMailSignIn.said
                    return item
                }
                if incomingHost.isEmpty {
                    item.incomingHost = servers.incomingHost
                    item.incomingPort = servers.incomingPort
                }
                if outgoingHost.isEmpty {
                    item.outgoingHost = servers.outgoingHost
                    item.outgoingPort = servers.outgoingPort
                }
                item.username = servers.username ?? username
            }
            guard !item.incomingHost.isEmpty, !item.outgoingHost.isEmpty,
                  (1...65535).contains(item.incomingPort), (1...65535).contains(item.outgoingPort) else {
                throw TiloEngine.Problem.noAnswer
            }
            submitted = true
            let added = try await engine.addMailAccount(address: address, displayName: displayName, username: item.username,
                incomingHost: item.incomingHost, incomingPort: item.incomingPort,
                outgoingHost: item.outgoingHost, outgoingPort: item.outgoingPort, password: Protected(password.handOver()))
            guard isCurrent() else { throw CancellationError() }
            guard !added.id.isEmpty, added.address.lowercased() == address.lowercased(), added.hasSecret else {
                throw TiloEngine.Problem.noAnswer
            }
            item.status = .connected
        } catch {
            guard isCurrent(), !(error is CancellationError) else { throw CancellationError() }
            // A lost receipt may be a successful write. Only offer a fresh password after a refusal.
            let fallback: AssistantWords
            if !submitted { fallback = .macMailServers }
            else if case TiloEngine.Problem.refused("refused", _) = error { fallback = .macMailCheck }
            else { fallback = .macMailUnconfirmed }
            let problem = Self.mailProblem(error, fallback: fallback)
            item.status = problem == .macMailCheck ? .needsPassword : .failed
            item.error = problem.said
        }
        return item
    }
}
#endif
