import AssistantCore
import Foundation
import Observation
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

@MainActor
@Observable
public final class AssistantModel {
    public enum SetupReviewStep: Equatable, Sendable { case provider, model, macContext }
    enum PairingHandoff: Equatable { case idle, waitingForSupervision, awaitingIntro }

    public internal(set) var failedSends: [Item.ID: FailedSend] = [:]
    public internal(set) var subAgentModel: String?
    @ObservationIgnored var cancelFieldStepping: (@MainActor () -> Bool)?
    @ObservationIgnored public let source: any AssistantSource
    @ObservationIgnored let snapshots: SnapshotCache
    @ObservationIgnored var standsFromSnapshot = false
    @ObservationIgnored var snapshotPerson: Person.ID?
    @ObservationIgnored var resetDraftOwner: Person?
    @ObservationIgnored var sent: [Chat: [Sent]] = [:]
    @ObservationIgnored var sendingTasks: [UUID: Task<Void, Never>] = [:]
    @ObservationIgnored var sendTail: [Chat: (id: UUID, task: Task<Void, Never>)] = [:]

    public internal(set) var session: Session?
    public internal(set) var reach = Reach.unknown
    public internal(set) var joinStops = false
    public internal(set) var joinApproved: Date?
    public internal(set) var look: Look?
    public internal(set) var subAgents: [SubAgent] = []
    public internal(set) var tasks: [AssistantTask] = []
    public internal(set) var proposals: [ProposedTask] = []
    public internal(set) var selectedProposals: Set<ProposedTask.ID> = []
    @ObservationIgnored var knownProposalIDs: Set<ProposedTask.ID> = []
    public internal(set) var isStartingProposals = false
    public internal(set) var isRequestingProposals = false
    public internal(set) var automations: [Automation] = []
    public internal(set) var supervision = Supervision()
    public internal(set) var macContext: MacContextState = .unsupported
    var retryingMacReview = false
    var finishingIntro = false
    public internal(set) var conversations: [Chat: Conversation] = [:]
    public internal(set) var threads: [AssistantThread.ID: AssistantThread] = [:]
    @ObservationIgnored var modelLoad: Task<Void, Never>?
    public internal(set) var models: [ModelChoice] = []
    public internal(set) var providers: [ProviderChoice] = []
    public internal(set) var keyStep: KeyStep?
    var mended: Set<Item.ID> = []
    public internal(set) var setup = Setup.unknown
    public internal(set) var isLinkingProvider = false
    public internal(set) var isChoosingModel = false
    public internal(set) var setupBackStep: SetupReviewStep?
    var pairingHandoff: PairingHandoff = .idle
    public internal(set) var pairingSaid: [String] = []
    @ObservationIgnored var handed: String?
    @ObservationIgnored var pendingOpen: OpenTarget?
    public internal(set) var sinceLeft: SinceLeft?

    public var place = Place.chat(.main) {
        didSet {
            #if os(macOS)
            if oldValue != place { openedTask.clear() }
            #endif
        }
    }
    public var showsSidebar = true
    public var showsPanelInMain = true
    #if os(macOS)
    public var showsPanelElsewhere = true
    public let openedTask = OpenedTask()
    #else
    public var showsPanelElsewhere = false
    #endif
    public var panelTab = PanelTab.active
    public var drafts: [Chat: Draft] = [:]
    public var problem: String?
    @ObservationIgnored var endedSaid: String?
    var endedDetails: String?
    public var problemDetails: String? { problem != nil && problem == endedSaid ? endedDetails : nil }
    public var asksForJob = false
    public var showsIMessageSetup = false
    public var iMessageClaim: IMessageClaim?
    public internal(set) var isWorkingIMessage = false
    public var iMessageProblem: String?
    public var selecting: PieceWords?
    var openTabStore: [LiveThing] = []
    var activePaneKeys: [String] = []
    public internal(set) var liveTitlesByMountKey: [String: String] = [:]
    public static let maxStagePanes = 3

    #if os(macOS)
    @ObservationIgnored public var pasteboard = NSPasteboard.general
    #else
    @ObservationIgnored public var pasteboard = UIPasteboard.general
    #endif
    @ObservationIgnored public var stopsLive: (@MainActor (LiveThing.ID) async -> Void)?
    #if os(macOS)
    @ObservationIgnored var hasLiveWindow: (@MainActor (String) -> Bool)?
    #endif
    public var shownItem: Item.ID?
    public internal(set) var fieldCalls = 0
    public internal(set) var openReplies: [Item.ID: [Item]] = [:]
    public var readingReplies: Replies?
    var notTakenUp: Set<Chat> = []
    @ObservationIgnored var takeUpPatience: Duration = .seconds(45)
    @ObservationIgnored var takeUpWaits: [Chat: Task<Void, Never>] = [:]
    @ObservationIgnored public var told: ((Item, Chat) -> Void)?
    @ObservationIgnored public var settled: ((Item, Chat) -> Void)?
    @ObservationIgnored public var offered: ((Item, Chat) -> Void)?
    @ObservationIgnored var listeners: [Task<Void, Never>] = []
    @ObservationIgnored var chats: [Chat: Task<Void, Never>] = [:]

    public convenience init(source: any AssistantSource) {
        self.init(source: source, snapshots: SnapshotCache())
    }

    public init(source: any AssistantSource, snapshots: SnapshotCache) {
        self.source = source
        self.snapshots = snapshots
        take(snapshots)
    }

    isolated deinit {
        for listener in listeners { listener.cancel() }
        for listener in chats.values { listener.cancel() }
    }

    private var waitsForFirstTry: Bool {
        guard let person, reach == .unknown else { return false }
        switch setup {
        case .unknown, .findingAssistant, .makingAssistant, .makingWorkspace: return true
        case .noAssistant, .assistantStopped: return standsFromSnapshot && snapshotPerson == person.id
        case .needsProvider, .needsModel, .ready: return false
        }
    }
    public var isStarting: Bool { reach == .unknown || setup == .findingAssistant || setup == .makingWorkspace || waitsForFirstTry }
    public var day: PersonDay? { supervision.day }
    public var introStarting: Bool { setup == .ready && day?.intro == .going }
    public var needsMacContextSetup: Bool {
        guard person != nil, !joinStops, reach != .unreachable, setup == .ready, macContext.isSupported else { return false }
        // An introduction finished on another device survives a fresh cache.
        // A held, missing or stale briefing still needs the Mac review step.
        if day?.intro == .done, macContext.isBriefingReady, macContext.allowsLocalContext { return false }
        return !macContext.hasCompletedOnboardingStep
    }

    // Only the shared day can confirm Finish. A local Continue on a matching
    // briefing can resume Personalize, including after a lost day/profile read.
    private var needsPersonalization: Bool {
        switch day?.intro {
        case .going: return true
        case .done, .paused: return false
        case .notStarted, .unknown, nil:
            return macContext.isSupported && macContext.hasCompletedOnboardingStep &&
                macContext.isBriefingReady && macContext.allowsLocalContext
        }
    }
    public var showsSetupFunnel: Bool {
        guard person != nil, !joinStops, reach != .unreachable else { return false }
        if setupBackStep != nil { return true }
        switch setup {
        case .makingWorkspace, .makingAssistant, .noAssistant, .assistantStopped, .needsProvider, .needsModel: return true
        case .ready: return needsMacContextSetup || needsPersonalization || (pairingHandoff != .idle && (day == nil || day?.intro == .notStarted))
        case .unknown, .findingAssistant: return pairingHandoff != .idle
        }
    }
    func take(setup newSetup: Setup) {
        setup = newSetup
        if case .assistantStopped = newSetup { setupBackStep = nil }
        if case .needsProvider = newSetup {} else { isLinkingProvider = false }
        if case .needsModel = newSetup {} else { isChoosingModel = false }
        refreshPairingHandoff()
    }
    func applyProposals(_ next: [ProposedTask]) {
        proposals = next; let liveIDs = Set(next.map(\.id))
        var sel = selectedProposals.intersection(liveIDs)
        for p in next where !knownProposalIDs.contains(p.id) { sel.insert(p.id) }
        selectedProposals = sel; knownProposalIDs = liveIDs; if !next.isEmpty { isRequestingProposals = false }
    }
    func clearProposals() { proposals = []; selectedProposals = []; knownProposalIDs = []; isStartingProposals = false; isRequestingProposals = false }
    func refreshPairingHandoff() {
        guard pairingHandoff != .idle, setup == .ready else { return }
        if macContext.isSupported, macContext.hasCompletedOnboardingStep, conversation(.main).isLoaded {
            pairingHandoff = .idle
        } else if let intro = day?.intro { if intro != .notStarted { pairingHandoff = .idle } }
        else if pairingHandoff == .awaitingIntro, conversations[.main]?.isLoaded == true { pairingHandoff = .idle }
    }
    public var isInSetupProcess: Bool { person != nil && !joinStops && reach != .unreachable && setup == .ready && setupBackStep == nil && !needsMacContextSetup && needsPersonalization }
    public var setupStepIndex: Int {
        if let back = setupBackStep { return back == .macContext ? 3 : 2 }
        return setup == .ready ? (macContext.isSupported ? (needsMacContextSetup ? 3 : 4) : 3) : 2
    }
    public var canStepBackInSetup: Bool {
        if let back = setupBackStep { return back != .provider }
        switch setup { case .needsModel: return true; case .ready: return needsMacContextSetup || isInSetupProcess; default: return false }
    }
    public func stepBackInSetup() {
        dismissProblem()
        if let back = setupBackStep {
            if back == .macContext { setupBackStep = .model; loadModels() } else if back == .model { setupBackStep = .provider; loadModels() }
            return
        }
        if case .needsModel = setup { setupBackStep = .provider; loadModels() }
        else if setup == .ready {
            if isInSetupProcess && macContext.isSupported { setupBackStep = .macContext }
            else if isInSetupProcess || needsMacContextSetup { setupBackStep = .model; loadModels() }
        }
    }
    public func jumpToSetupStep(_ stepIndex: Int) {
        guard stepIndex >= 2, stepIndex < setupStepIndex else { return }; dismissProblem()
        if stepIndex == 2 { setupBackStep = .model; loadModels() } else if stepIndex == 3, macContext.isSupported { setupBackStep = .macContext }
    }
    public func returnFromSetupBackStep() {
        dismissProblem()
        if setupBackStep == .provider {
            if case .needsModel = setup { setupBackStep = nil } else { setupBackStep = .model; loadModels() }
        } else { setupBackStep = nil }
    }
    public var setupTopics: [SetupTopic] {
        [SetupTopic(id: "about", label: AssistantWords.setupTopicAbout.said, done: !supervision.learned.isEmpty || supervision.learnedCount > 0),
         SetupTopic(id: "priorities", label: AssistantWords.setupTopicPriorities.said, done: !supervision.importance.isEmpty),
         SetupTopic(id: "accounts", label: AssistantWords.setupTopicAccounts.said, done: !supervision.connections.isEmpty),
         SetupTopic(id: "schedule", label: AssistantWords.setupTopicSchedule.said, done: day.map { $0.workdays != 0 && $0.starts != nil && $0.ends != nil } ?? false),
         SetupTopic(id: "quiet-focus", label: AssistantWords.setupTopicQuietFocus.said, done: day.map { !$0.quiet.isEmpty || !$0.focus.isEmpty } ?? false)]
    }
}
