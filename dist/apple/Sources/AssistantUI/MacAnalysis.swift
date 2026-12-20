import AssistantCore
import SwiftUI

enum MacAnalysis: Int, CaseIterable, Identifiable {
    case scan, projects, company, profile, review, briefing
    var id: Int { rawValue }
    var named: AssistantWords {
        switch self {
        case .scan: .macStageScan
        case .projects: .macStageProjects
        case .company: .macStageCompany
        case .profile: .macStageProfile
        case .review: .macStageReview
        case .briefing: .macStageBriefing
        }
    }
    static func now(_ s: MacContextState) -> MacAnalysis? {
        if s.isScanning { return .scan }; guard s.isAnalyzing else { return nil }
        return switch s.distillationStage {
        case "company": .company
        case "ceo", "profile": .profile
        case "chairman", "review": .review
        case "briefing": .briefing
        default: .projects
        }
    }
    static func waits(_ s: MacContextState) -> Bool { !s.isScanning && s.isAnalyzing && (s.distillationStage == nil || s.distillationStage == "queued") }
    static func stopped(_ s: MacContextState) -> Bool { !s.isScanning && s.analysisFailed }
    static func detail(_ s: MacContextState) -> String? {
        guard let detail = s.distillationDetail else { return nil }
        // Older responders described recovery actions independently of the actual offer.
        if s.analysisFailed {
            switch detail {
            case "I couldn't reach the model to check this update.": return AssistantWords.macUpdateMissing.said
            case "Analysis could not reach the model — you can continue or retry anytime.": return AssistantWords.macPlanMissing.said
            case "Analysis returned an unreadable response — you can continue or retry anytime.": return AssistantWords.macPlanUnreadable.said
            case "Could not save analysis — you can continue or retry anytime.": return AssistantWords.macSaveFailed.said
            default: break
            }
        }
        let text = detail.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }
}

struct LiveReach {
    let names: [String]; let waits: Int
    init(_ facts: Supervision, _ mac: MacContextState) {
        var names: [String] = []
        for n in facts.connections.filter({ !$0.needsSignIn }).map(\.name) + mac.mcpConnections.filter({ $0.status == .connected }).map(\.name) + mac.mailAccounts.filter({ $0.status == .connected }).map(\.address) where !names.contains(n) { names.append(n) }
        self.names = names
        waits = facts.connections.filter(\.needsSignIn).count + mac.mcpConnections.filter { [.discovered, .needsBrowserAuth, .needsToken, .failed].contains($0.status) }.count
            + mac.mailAccounts.filter { [.needsPassword, .failed].contains($0.status) }.count + mac.devAuthItems.filter { $0.status == .needsPassphrase }.count
    }
    var line: Wording.Line {
        guard !names.isEmpty else { return Wording.Line(first: AssistantWords.liveNone.said, second: AssistantWords.liveConnectionsNote.said) }
        let shown = Array(names.prefix(3)) + (names.count > 3 ? [AssistantWords.moreCount.said(["count": String(names.count - 3)])] : [])
        return Wording.Line(first: AssistantWords.counted(names.count, one: .liveCountOne, many: .liveCountMany), second: shown.joined(separator: ", "))
    }
    var attention: String? { waits > 0 ? AssistantWords.counted(waits, one: .needYouOne, many: .needYouMany) : nil }
}

enum MacSnapshot {
    static func said(_ s: MacContextState, _ wording: Wording) -> String {
        guard s.hasSyncedData else { return AssistantWords.snapshotNever.said }
        let count = String(s.activeSourceCount); guard let at = s.lastSyncedAt else { return AssistantWords.macContextSourcesActive.said(["count": count]) }
        let rel = RelativeDateTimeFormatter(); rel.unitsStyle = .abbreviated; rel.locale = wording.locale
        return AssistantWords.snapshotLine.said(["count": count, "when": rel.localizedString(for: at, relativeTo: wording.now)])
    }
}
