#if os(macOS)
import AssistantCore
import SwiftUI

public typealias RosterStep = AssistantTask.Step

/// Presentation details accompanying tasks and sub-agent sessions. Missing fields stay absent.
public struct RosterInspectorData: Sendable {
    public var tasks: [AssistantTask.ID: RosterTaskInfo]
    public var agents: [SubAgent.ID: RosterAgentInfo]

    public init(tasks: [AssistantTask.ID: RosterTaskInfo] = [:], agents: [SubAgent.ID: RosterAgentInfo] = [:]) {
        self.tasks = tasks
        self.agents = agents
    }
}

extension RosterInspectorData {
    @MainActor func info(for id: AssistantTask.ID, model: AssistantModel) -> RosterTaskInfo {
        var info = tasks[id] ?? .init()
        if info.workers.isEmpty {
            info.workers = model.subAgents.filter { $0.task == id }.map { .subAgent($0.id) }
        }
        if info.steps.isEmpty {
            info.steps = model.tasks.first { $0.id == id }?.steps ?? []
        }
        return info
    }
}

extension EnvironmentValues {
    @Entry public var rosterInspectorData = RosterInspectorData()
}

public struct RosterTaskInfo: Sendable {
    public var startedByLine: String?
    public var workers: [Chat]
    public var steps: [RosterStep]
    public var files: [RosterInspectorFile]
    public var activity: [RosterActivity]
    public var completedSteps, totalSteps: Int?

    public init(startedByLine: String? = nil, workers: [Chat] = [], steps: [RosterStep] = [],
                files: [RosterInspectorFile] = [], activity: [RosterActivity] = [],
                completedSteps: Int? = nil, totalSteps: Int? = nil) {
        self.startedByLine = startedByLine
        self.workers = workers
        self.steps = steps
        self.files = files
        self.activity = activity
        self.completedSteps = completedSteps
        self.totalSteps = totalSteps
    }
}

public struct RosterInspectorFile: Sendable {
    public var title, icon: String
    public var app, kind: String?
    public var live: LiveThing?
    public var url: URL?
    public var isLive, monospaced: Bool

    public init(_ title: String, icon: String = "i-file", app: String? = nil, kind: String? = nil,
                live: LiveThing? = nil, isLive: Bool = false, monospaced: Bool = false, url: URL? = nil) {
        self.title = title
        self.icon = icon
        self.app = app
        self.kind = kind
        self.url = url
        self.live = live
        self.isLive = isLive
        self.monospaced = monospaced
    }
}

public struct RosterActivity: Sendable {
    public var time, words: String

    public init(_ time: String, _ words: String) {
        self.time = time
        self.words = words
    }
}

public struct RosterAgentInfo: Sendable {
    public var hostLabel, modelName, folder, canRead, cannotRead: String?
    public var steps: [RosterStep]
    public var files: [RosterInspectorFile]
    public var usage: [String]
    public var screen: RosterScreenPreview?
    public var screenCaption: String?
    public var thumbnail: RosterScreenPreview?

    public init(hostLabel: String? = nil, modelName: String? = nil, folder: String? = nil, canRead: String? = nil, cannotRead: String? = nil,
                steps: [RosterStep] = [], files: [RosterInspectorFile] = [], usage: [String] = [],
                screen: RosterScreenPreview? = nil, screenCaption: String? = nil, thumbnail: RosterScreenPreview? = nil) {
        self.hostLabel = hostLabel
        self.modelName = modelName
        self.folder = folder
        self.canRead = canRead
        self.cannotRead = cannotRead
        self.steps = steps
        self.files = files
        self.usage = usage
        self.screen = screen
        self.screenCaption = screenCaption
        self.thumbnail = thumbnail
    }
}

public enum RosterScreenPreview: Sendable {
    case terminal([String])
    case web
}
#endif
