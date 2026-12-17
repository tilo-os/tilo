import AssistantClosed
import AssistantCore
#if os(macOS)
import AssistantMacContext
#endif
import Foundation
import ShellCore
import SwiftUI
import TiloLive

/// `AssistantSource` on Tilo itself: the app as the person's own device, through the engine.
///
/// It answers what Tilo answers a device, and says so where Tilo does not yet: a call that
/// nothing in Tilo can take throws `SourceProblem.refused` with a sentence that is true, and a
/// read that nothing answers gives what is known (nothing) and stays silent.
///
/// - The conversation, the question that waits, sub-agents and what was learned are records
///   Chat keeps: read through the page's own mount and heard by the page's word of a change.
/// - The person's models, their vault and their events are providers of their own on their
///   host: asked through the session the page holds, as the person on this device
///   (`TiloEngine.ask`). They are asked when the device gets in and after a call of this app
///   changed them, never on a clock.
/// - A secret goes from the protected field into the one call that carries it to the host's
///   vault. The conversation is told the item's reference and nothing else.
@MainActor
public final class TiloSource: AssistantSource {
    /// Which of Chat's conversations is the main chat.
    public enum MainChat: Sendable, Equatable {
        /// The person's own conversation with the assistant they keep. It needs Chat's agents.
        case assistant
        /// One conversation by its id: for a site whose Chat keeps no agents yet, and for a check.
        case conversation(id: String, name: String)
        /// The person's conversation with one agent, named by its id: for a site whose page
        /// does not say which agents its workspace keeps, and for a check.
        case agent(id: String, name: String)
    }

    public let engine: TiloEngine
    /// Where live things stand. The app puts `engineRest` into its root view.
    public let stage: LiveStage
    /// The one place that follows what the parts of the window show (`ChangeFollower`): a part
    /// says what it shows and how it reads it again, and reads again at the page's word.
    public private(set) lazy var follows = ChangeFollower(engine: engine)

    let mainChat: MainChat
    let defaults: UserDefaults
    let livesInOwn: Bool
    /// What this device calls itself where it says that its person saw something.
    let deviceName: String
    /// What the person's server told them, by the message of Chat each thing names.
    var toldByMessage: [String: ToldThing] = [:]
    /// Latest log entry seen per told id (by highest `place`), so a retried away-summary
    /// read never reverts an already-resolved entry back to waiting.
    var latestToldByID: [String: ToldThing] = [:]
    /// The things told that still wait for the person, by the piece each is shown as.
    var toldPieces: [Chat: [Item.ID: String]] = [:]
    /// The things told that offer something to press, by the piece each is shown as.
    var toldOffered: [Chat: [Item.ID: ToldThing]] = [:]
    /// The piece of the main chat each thing told is shown as, by the thing's id.
    var toldShown: [String: Item.ID] = [:]
    /// What the person was told while they were away, as their server counted it when this device got in.
    var toldSince: ToldSince?
    let since = Told<SinceLeft?>(nil)
    /// The place in the server's log that was read up to.
    var toldUpTo = 0
    var followsTold = false
    /// The device is in and what its person is told is to be followed.
    var toldWanted = false
    /// The server tells nothing this way, or does not hold an ask until its log moves.
    var toldRefused = false
    /// Whether this app read her server's log since it started. What the log held before that
    /// is no news.
    var toldRead = false
    /// Whether the log was read on this way in, before the conversation was said.
    var toldFresh = false
    /// How long a read with nothing in it is doubted where pieces are held.
    var emptyDoubt: Duration = .seconds(3)
    /// How long after a conversation was said empty its first pieces are still what the device
    /// kept, come a moment late, and no news.
    var settling: Duration = .seconds(20)
    /// How long an ask of her server that failed waits before it is made again, the first time.
    /// The wait doubles each time, up to a minute.
    var firstPause: Duration = .seconds(1)
    /// How often one ask of her server on the way to her assistant is made in all, where it
    /// goes unanswered or is answered with nothing in it, before the main chat says so.
    var setupAsks = 5
    /// How long the ask for which workspace is her own is out before the main chat says that
    /// her server is making that workspace.
    var makingAfter: Duration = .seconds(10)
    /// How long after the main chat said that her server left the finding of her assistant
    /// unanswered it is begun again by itself, the first time. The wait doubles each time, up
    /// to a minute.
    var findingPause: Duration = .seconds(15)
    /// Her server's asks beside the conversation, made again where one of them went unanswered.
    let serverAgain = Again()
    /// The ask for what came while she was away, made again where it went unanswered.
    let sinceAgain = Again()
    /// The finding of her assistant, begun again where her server left it unanswered and the
    /// main chat said so.
    let findingAgain = Again()
    /// What she saw on this device that her server has not heard yet: each thing it told her
    /// of, by its id, with how she saw it. It is said again until her server has heard it.
    var unheard: [String: String] = [:]
    let hearing = Again()
    /// Whether word that she saw something is on its way right now: one round goes at a time.
    var saysSeen = false
    static let routeKey = "TiloLiveRoute"
    static let chosenWorkspaceKey = "TiloLiveChosenWorkspace"
    static let personKey = "TiloLivePerson"
    /// Kept from the moment the app was told that the workspace it was let into is gone until
    /// the device is paired again or its person signs out: the way in says why it stands there.
    static let resetKey = "TiloLiveReset"
    var wasReset = false
    /// Kept from the moment a device where the person is signed in approved this one until the
    /// device is its person's here, another link is taken or it is signed out: the workspace
    /// it was let into, and when. The store holds the device that was approved, so the app's
    /// next start goes on as that device, whatever stopped it, and pairs nothing a second time.
    static let approvedKey = "TiloLiveApproved"
    /// The join that was approved and has not made this device its person's yet.
    var approved: (route: String, at: Date)?
    let approvals = Told<Date?>(nil)
    /// Which look the page draws in, as the page itself says it (`pageLook()`).
    let pageLooks = Told<Look?>(nil)
    /// Whether the person's Tilo answers and does not let this device in (`joinStops()`).
    let joins = Told<Bool>(false)

    var person: Person?
    /// The ask for the person's name that goes on beside the way in.
    var naming: Task<Void, Never>?
    /// The person's identity, as Chat names the author of what they write.
    var me: String?
    /// The agent that is the person's assistant, by its id among the agents Chat keeps.
    var assistant: String?
    // Keep the primary through a pause or reconnect. Losing a list response
    // must not turn a returning owner into first-run setup.
    var primaryID: String?
    enum Provisioning { case firstRun, creating, refused, readOnly }
    var provisioning = Provisioning.firstRun
    var signedRoster = false
    var rosterRevision = 0
    var recipient: ChatRecipient?
    /// Whether the page names a member by its kind (`{"person": …}`), and so spells the id of
    /// a conversation between members with their kinds.
    var namesKinds = true
    /// Whether the person's own workspace was asked for since this device got in.
    var soughtOwn = false
    /// The person's own workspace, as their server named it when it was asked for.
    var ownRoute: String?
    /// An explicit workspace route chosen by the person in Assistant -> Workspaces so
    /// reconnecting stays in that workspace instead of snapping back to `ownRoute`.
    var chosenWorkspaceRoute: String?
    /// Whether the page stands in the person's own workspace, on their server's word.
    var standsInOwn = false
    /// What the app comes back to: the page this device stood in before it left the front. An app
    /// that was away goes back into that page as the device the store holds, so a person whose
    /// web view the system took while they were answering someone else finds their conversation,
    /// and not a way in that says Tilo could not be reached.
    var heldIn: String?
    /// The app left the front, and has not been in it since.
    var away = false
    /// Whether the person's assistant is being found right now: two at once could make two.
    var finding = false
    /// The page is in and what a start reads behind it is not all read yet: her assistant, her
    /// conversation with it, what answers for it. Until it is, nothing is said of what is not
    /// read yet, so that one word stands from the look for her assistant until the main chat does.
    var starts = false
    /// How often this page refused to read the workspace's agents since the device got in. A
    /// page that just got in publishes them a moment later, so they are asked for again at its
    /// next words; a page that never does is left alone after a few.
    var agentsRefused = 0
    /// What the main chat says of the person's providers, as their server last listed them.
    var providerSetup = Setup.unknown
    /// Nor one of what was learned.
    var keepsNothingLearned = false
    /// What was learned about the person, read from their single `person:chat.learned` CRDT record.
    var learnedInChat: [Supervision.Learned] = []
    /// The person's connections as their server last listed them, and what was asked of it for
    /// a card in a conversation (Connections.swift).
    var connected = Connected()

    /// One conversation as it is held: the id Chat keeps it under, and its pieces.
    struct Feed {
        var conversation: String?
        var held: [Item] = []
        var told = false
        /// Since when a read with nothing in it is doubted, while pieces are held.
        var emptySince: ContinuousClock.Instant?
        /// Since when it stands said with nothing in it.
        var saidEmptyAt: ContinuousClock.Instant?
        /// Whether an agent is at work on a message of it.
        var answering = false
        var listeners: [UUID: AsyncStream<ConversationChange>.Continuation] = [:]
    }

    var feeds: [Chat: Feed] = [.main: Feed()]
    let threadList = Told<[AssistantThread]>([])
    var threadReferences: [AssistantThread.ID: JSON] = [:]
    var threadMount = false
    var looking = false
    /// What this device saw of the turns that write replies.
    var turns = TurnWatch()
    var again = false
    /// Until when a recently sent message expects an incoming reply even across a page reconnect.
    var sentRecently: ContinuousClock.Instant?
    var surveying = false
    var surveyAgain: Survey?
    var agentPermissionReadGeneration: Int?
    var agentPermissionsWanted = false

    let sessions = Told<Session>(.signedOut)
    let reaches = Told<Reach>(.unknown)
    /// Why the last pairing ended without letting this device in, in the page's own sentence.
    let endings = Told<String?>(nil)
    /// The technical details the page offers under that sentence, where it shows them.
    let endingDetails = Told<String?>(nil)
    /// Whether a link was taken here and the device has not got in since.
    var pairsNow = false
    /// Whether the page just got in and who the main chat is with is still being found.
    var finds = false
    /// The calls that wait for the device's way in to end.
    var waitingIn: [CheckedContinuation<Void, Never>] = []
    let agents = Told<[SubAgent]>([])
    let taskList = Told<[AssistantTask]>([])
    let proposalList = Told<[ProposedTask]>([])
    let automationList = Told<[Automation]>([])
    let supervisionNow = Told<Supervision>(Supervision())
    var sessionGen = 0, dayRefused = false, profilesRefused = false, iMessageRefused = false
    var rejectedDayZone: String?
    let assistantDay = AssistantDay()
    let setups = Told<Setup>(.unknown)
    private var listening: [Task<Void, Never>] = []
    let closedKeys: (any ClosedKeyStore)?
    var closedKey: ClosedKey?
    var address: AssistantCore.PushAddress?
    var addressHanded = false
    var activityStartAddress: AssistantCore.PushAddress?
    var activityAddresses: [String: AssistantCore.PushAddress] = [:]
    var connectedPasswordManager: String?
    let handing = Again()
    var download: TiloFiles.Download = TiloFiles.download
    var readsTasks = false, tasksWanted = false
    let tasksAgain = Again()
    var activeTasksPoll: Task<Void, Never>?
    var readsProposals = false, proposalsWanted = false, proposalsRefused = false
    var cards = EventCards()
    #if os(macOS)
    var macContextCoordinator: MacContextCoordinator?
    #elseif os(iOS)
    var phoneContextCoordinator: PhoneContextCoordinator?
    #endif

    /// - Parameters:
    ///   - store: the name of the store the device's key is kept in, the same at every launch.
    ///   - livesInOwn: the assistant lives in the person's own workspace on their host: a device
    ///     that was let in elsewhere goes there, where the page can say which workspace that is.
    ///   - defaults: where the app keeps the workspace it was paired into and the person's name.
    ///   - deviceName: what this device is called where its person lets it in and lists their
    ///     devices.
    ///   - closedKeys: where the device's key for being told while the app is closed is kept,
    ///     in a build that has the push right; nil in any other, which is then told nothing
    ///     while it is closed and asks nothing for it.
    public convenience init(settings: ShellSettings, store: UUID, mainChat: MainChat = .assistant, livesInOwn: Bool = true,
                            defaults: UserDefaults = .standard, deviceName: String = "", closedKeys: (any ClosedKeyStore)? = nil) {
        self.init(engine: TiloEngine(settings: settings, store: .kept(store), deviceName: deviceName), mainChat: mainChat,
                  livesInOwn: livesInOwn, defaults: defaults, deviceName: deviceName, closedKeys: closedKeys,
                  enableMacContext: true)
    }

    /// On an engine that is there already: for a check that keeps nothing.
    package init(engine: TiloEngine, mainChat: MainChat, livesInOwn: Bool, defaults: UserDefaults, deviceName: String = "",
                 closedKeys: (any ClosedKeyStore)? = nil, enableMacContext: Bool = false) {
        self.engine = engine
        self.closedKeys = closedKeys
        self.deviceName = deviceName
        stage = LiveStage(engine: engine)
        self.mainChat = mainChat
        self.livesInOwn = livesInOwn
        self.defaults = defaults
        #if os(macOS)
        if enableMacContext {
            let coordinator = MacContextCoordinator(engine: engine, defaults: defaults)
            macContextCoordinator = coordinator
            coordinator.onDistillationCompleted = { [weak self] in
                guard let self else { return }
                await self.survey(.server)
                guard self.assistant != nil else { return }
                if !self.dayRefused { await self.readDay() }
                await self.look(); await self.readProposals(); await self.readTasks()
            }
        }
        #elseif os(iOS)
        if enableMacContext { phoneContextCoordinator = PhoneContextCoordinator(engine: engine, defaults: defaults) }
        #endif
        if let kept = defaults.array(forKey: TiloSource.personKey) as? [String], kept.count == 3 {
            provisioning = .readOnly
            person = Person(id: .init(kept[0]), name: kept[1], workspace: kept[2])
            me = kept[0]
            // The key this device handed its person's server at an earlier launch.
            closedKey = closedKeys?.read()
        }
        wasReset = defaults.bool(forKey: TiloSource.resetKey)
        chosenWorkspaceRoute = defaults.string(forKey: TiloSource.chosenWorkspaceKey)
        if let kept = defaults.array(forKey: TiloSource.approvedKey) as? [String], kept.count == 2, let at = TimeInterval(kept[1]) {
            approved = (kept[0], Date(timeIntervalSinceReferenceDate: at))
            approvals.set(approved?.at)
        }
        sessions.set(sessionNow)
        let engine = engine
        listening = [
            Task { [weak self] in
                for await state in engine.states() { await self?.stood(state) }
            },
            Task { [weak self] in
                // Light or dark as the page draws: the frame around it draws in the same.
                for await look in engine.looks() {
                    var said: Look?
                    if let look { said = look == .dark ? .dark : .light }
                    self?.pageLooks.set(said)
                }
            },
            Task { [weak self] in
                // A try that ends in the sentence of the one before changes no state.
                for await _ in engine.triesEnded() { self?.sayReach(); self?.sayEndingDetails() }
            },
            Task { [weak self] in
                for await _ in engine.changes() {
                    await self?.look()
                    await self?.survey(.records)
                    // Where the following of what the person is told ended, it begins again.
                    if self?.toldWanted == true { self?.followTold() }
                }
            },
        ]
        // The Tasks panel and Chat read again when the page says that something they keep in the
        // workspace changed. Their other moments stay: they are what they read at where a page
        // tells nothing this way.
        follows.follow(Followed(app: "so.tilo.tasks")) { [weak self] in
            await self?.readTasks()
            await self?.readProposals()
        }
        follows.follow(Followed(app: "so.tilo.chat")) { [weak self] in await self?.look() }
        // A device that was paired before comes back as itself. So does one that was approved
        // and stopped before it got in: its store holds that device, and nothing is paired again.
        if let route = defaults.string(forKey: TiloSource.routeKey) ?? approved?.route {
            try? engine.open(route: route)
            // Its first word is that it is on its way in, never the plain way in.
            sessions.set(sessionNow)
        }
    }

    deinit {
        for task in listening { task.cancel() }
    }

    // MARK: Plumbing

    static func notServedYet(_ code: String) -> Bool { code == "not_ready" || code == "remote_actions_unavailable" }

    static func offersNone(_ code: String) -> Bool {
        !notServedYet(code) && ["unknown_action", "unknown_resource", "unknown_app", "unavailable"].contains(code)
    }

    /// An enum's case, however the read spells it: the bare word, or `{"$variant": word}`.
    static func variant(_ value: JSON?) -> String? {
        value?.string ?? value?["$variant"]?.string
    }

    /// A place as a person reads it: the site's or the server's name, without scheme or port.
    static func placeName(_ place: String) -> String {
        URLComponents(string: place)?.host ?? place
    }

    /// Every place a secret belongs to, by its name, each once and in the order given: a mail
    /// account's password belongs to the server its mail is read from and to the one it is sent
    /// through, and a person reads both before they type it.
    static func placeNames(_ places: JSON?) -> String {
        var names: [String] = []
        for place in (places?.array ?? []).compactMap(\.string) {
            let name = placeName(place)
            if !names.contains(name) { names.append(name) }
        }
        return names.joined(separator: ", ")
    }

    var noAssistant: SourceProblem { .refused("You have no assistant in this workspace yet") }

    /// What a person reads where a call made while their page is not in meets a page that is not
    /// in: the device is still their Tilo's, and the way in is what does the call.
    private static let pageOnItsWay = "Your Tilo is still opening, and this went no further. Try it again in a moment."

    /// What a call made of a page that is not in says: nothing at all where nobody is signed in,
    /// since the way in is what such a device shows, and a sentence a person reads otherwise.
    var notOpen: SourceProblem {
        person == nil ? .signedOut : .refused(TiloSource.pageOnItsWay)
    }

    /// Run a call and say a failure the way the views read one.
    ///
    /// A page that is not in is no unreachable Tilo: the device is its person's, and the call is
    /// made again when the page is in. It says so in words, so that a press that met one — a
    /// send, a stop — is answered rather than saying that Tilo cannot be reached.
    func taken(_ call: @MainActor () async throws -> Void) async throws {
        await tried()
        do {
            try await call()
        } catch TiloEngine.Problem.refused(let code, let reason) {
            throw SourceProblem.refused(reason.isEmpty ? code : reason)
        } catch TiloEngine.Problem.notOpen {
            throw notOpen
        } catch TiloEngine.Problem.alreadyDone {
            // It is done already, by this page or another device of the person's: the press
            // asked for what it now sees, and nothing is said of it.
        } catch is TiloEngine.Problem {
            throw reaches.now == .unreachable ? SourceProblem.unreachable : notOpen
        }
    }
}

/// Something that is done again by itself where it did not go through: after a pause that
/// doubles each time, up to a minute, so that a busy server is not asked without end.
@MainActor
final class Again {
    private var pause: Duration?
    private var waiting: Task<Void, Never>?

    nonisolated init() {}

    /// It went through, or is wanted no more: nothing is done again, and the next pause is the first.
    func settle() {
        waiting?.cancel()
        waiting = nil
        pause = nil
    }

    /// It did not go through: `again` is done after the next pause, unless `settle` comes first.
    func later(first: Duration, _ again: @escaping @MainActor () async -> Void) {
        waiting?.cancel()
        let wait = pause ?? first
        pause = min(wait * 2, .seconds(60))
        waiting = Task {
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            // What is done again is not cut short where it settles this, or asks for itself again.
            await Task { await again() }.value
        }
    }
}

/// A value that is told to everyone who listens: what it is now, then each change.
@MainActor
final class Told<Value: Sendable & Equatable>: Sendable {
    private(set) var now: Value
    private var listeners: [UUID: AsyncStream<Value>.Continuation] = [:]

    nonisolated init(_ value: Value) {
        now = value
    }

    func set(_ value: Value) {
        guard value != now else { return }
        now = value
        for listener in listeners.values { listener.yield(value) }
    }

    func change(_ update: (inout Value) -> Void) {
        var next = now
        update(&next)
        set(next)
    }

    nonisolated func stream() -> AsyncStream<Value> {
        let (stream, continuation) = AsyncStream.makeStream(of: Value.self, bufferingPolicy: .bufferingNewest(16))
        let id = UUID()
        Task { @MainActor in
            self.listeners[id] = continuation
            continuation.yield(self.now)
        }
        continuation.onTermination = { [weak self] _ in
            Task { @MainActor in self?.listeners[id] = nil }
        }
        return stream
    }
}

extension TiloSource {
    /// What the app puts into its root view, unseen: where the engine's web view rests.
    public var engineRest: AnyView { AnyView(EngineRest(stage: stage)) }

    /// The view of a live thing that stands in a message.
    public func liveView(_ thing: AssistantCore.LiveThing, size: TiloLiveView.Size = .compact,
                         autoBrings: Bool = true,
                         onShowLive: (@MainActor () -> Bool)? = nil) -> AnyView {
        guard let live = TiloLive.LiveThing(id: thing.mountKey, title: thing.title, reference: thing.reference) else {
            return AnyView(EmptyView())
        }
        return AnyView(TiloLiveView(live, on: stage, size: size, autoBrings: autoBrings, onShowLive: onShowLive, says: TiloSource.said))
    }

    /// Side-by-side live panes sharing one `WKWebView` container in Mac Split Studio.
    public func liveGroupView(_ things: [AssistantCore.LiveThing]) -> AnyView {
        let live = things.compactMap { TiloLive.LiveThing(id: $0.mountKey, title: $0.title, reference: $0.reference) }
        guard !live.isEmpty else { return AnyView(EmptyView()) }
        return AnyView(TiloLiveGroupView(live, on: stage, says: TiloSource.said))
    }

    /// What a live thing's place says where its thing is not shown, in the app's own sentences.
    static func said(_ trouble: LiveStage.Trouble) -> String {
        switch trouble {
        case .notOffered: AssistantWords.viewNotOffered.said
        case .notShown: AssistantWords.liveNotShown.said
        }
    }
}
