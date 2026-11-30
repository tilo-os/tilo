import AssistantCore
import Foundation
import SwiftUI

extension AssistantModel {
    public enum Place: Hashable, Sendable { case chat(Chat), assistantView }
    public enum PanelTab: Hashable, Sendable, CaseIterable { case active, upNext, scheduled, resolved }
    public struct KeyStep: Equatable, Sendable { public var providers: [ProviderChoice]; public var picked: ProviderChoice.ID }
    public enum KeyWay: Equatable, Sendable, Identifiable {
        case anotherKey(ProviderChoice), anotherProvider
        public var id: String { switch self { case .anotherKey(let p): "key-\(p.id.value)"; case .anotherProvider: "provider" } }
        public var words: String { switch self { case .anotherKey(let p): AssistantWords.anotherKey.said(["name": p.name]); case .anotherProvider: AssistantWords.linkAnother.said } }
    }
    public struct ReplyWay: Equatable, Sendable { public var item: Item.ID; public var way: KeyWay }
    public struct FailedSend: Equatable, Identifiable, Sendable { public var id: Item.ID; public var submissionID: UUID; public var chat: Chat; public var reason: String }
    public enum ModelRole: Hashable, Sendable {
        case mainThread, subAgentTask
        public var workKinds: [WorkKind] { self == .mainThread ? [.request, .task] : [.subtask] }
    }
    public struct SetupTopic: Equatable, Identifiable, Sendable { public let id, label: String; public let done: Bool }
    public struct Replies: Equatable, Identifiable, Sendable {
        public var line: Item.ID; public var task: AssistantTask.ID; public var chat: Chat; public var items: [Item]?
        public var id: Item.ID { line }
    }
}

extension EnvironmentValues {
    @Entry public var wording = Wording()
    @Entry public var liveThingView: (@MainActor (LiveThing) -> AnyView)?
    @Entry public var liveStageView: (@MainActor (LiveThing) -> AnyView)?
    @Entry public var liveStageGroupView: (@MainActor ([LiveThing]) -> AnyView)?
    @Entry public var coversSecrets = false
}

extension LiveThing { public var called: String { Markdown.plainTitle(title) } }
public typealias SubAgentLocation = SubAgent.Location

extension SubAgent.Location {
    public var label: String { switch self { case .server: "Server"; case .macFolder: "Mac folder"; case .codingSandbox: "Coding sandbox" } }
    public static func of(_ agent: SubAgent) -> SubAgentLocation { agent.location ?? classify(agent.runsOn) }
    public static func classify(_ runsOn: String) -> SubAgentLocation {
        let lower = runsOn.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.isEmpty { return .server }
        let words = lower.split { !$0.isLetter && !$0.isNumber }
        if ["mac", "macbook", "macos", "folder", "local"].contains(where: words.contains) || lower.contains("/users/") || lower.hasPrefix("~/") { return .macFolder }
        if ["sandbox", "coding", "claude code", "codex", "workspace's machine", "workspace’s machine", "container"].contains(where: lower.contains) || words.contains("vm") { return .codingSandbox }
        return .server
    }
}

public struct SubAgentStatusBadge: Equatable, Sendable {
    public let state: SubAgent.State; public let label: String; public let isActive, canStop, needsAttention: Bool
    public init(state: SubAgent.State) {
        self.state = state
        (label, isActive, canStop, needsAttention) = switch state {
        case .working: ("Working", true, true, false); case .needsYou: ("Needs you", true, true, true)
        case .done: ("Done", false, false, false); case .failed: ("Failed", false, false, false); case .stopped: ("Stopped", false, false, false)
        }
    }
}

public struct SubAgentStripPlan: Equatable, Sendable {
    public struct GroupPill: Equatable, Sendable {
        public let count, needsYouCount, workingCount: Int; public let target: SubAgent.ID
        public var label: String { AssistantWords.subAgentsCount.said(["count": String(count)]) }
        public var detailLabel: String? { needsYouCount > 0 ? "\(needsYouCount) \(AssistantWords.needsYou.said)" : nil }
        public var accessibilityLabel: String { needsYouCount > 0 ? "\(label), \(needsYouCount) \(AssistantWords.needsYou.said)" : label }
    }
    public struct Entry: Identifiable, Equatable, Sendable {
        public let agent: SubAgent; public let badge: SubAgentStatusBadge; public let isWriting, isSelected: Bool
        public var id: SubAgent.ID { agent.id }
        public var accessibilityLabel: String { "\(agent.title), \(badge.label), \(AssistantWords.showSubAgent.said)" }
    }
    public let groupPill: GroupPill?; public let entries: [Entry]; public var isEmpty: Bool { entries.isEmpty }
}
