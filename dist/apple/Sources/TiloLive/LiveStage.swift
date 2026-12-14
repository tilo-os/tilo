import Combine
import CoreGraphics
import Foundation
import ShellCore
#if os(macOS)
import AppKit
#else
import UIKit
#endif

@MainActor
public final class LiveStage: ObservableObject {
    public enum State: Equatable, Sendable { case asleep, loading, live, livePicture, offline, failed(String) }
    public enum Trouble: Equatable, Sendable { case notOffered, notShown }

    public let engine: TiloEngine
    @Published public internal(set) var front: LiveThing.ID?
    @Published public internal(set) var activeHolderPlace: UUID?
    @Published public internal(set) var activeGroupID: UUID?
    @Published public internal(set) var activeLivePicturePlaces: Set<UUID> = []
    @Published public internal(set) var supportsLivePicture = true
    @Published public internal(set) var states: [LiveThing.ID: State] = [:]
    @Published public internal(set) var troubles: [LiveThing.ID: Trouble] = [:]
    @Published public internal(set) var pictures: [LiveThing.ID: LivePlatformImage] = [:]
    @Published public internal(set) var cachedPreviewIDs: Set<LiveThing.ID> = []
    @Published public internal(set) var sizes: [LiveThing.ID: CGSize] = [:]

    #if os(macOS)
    public var drawingBudget = 6; public var keptMountLimit = 8; public var hidesInlineBehindWorking = false
    #else
    public var drawingBudget = 3; public var keptMountLimit = 4; public var hidesInlineBehindWorking = true
    #endif
    public var limit: Int { get { keptMountLimit } set { keptMountLimit = newValue } }
    public var pictureMaxPx = 640

    let thumbnailStore: ThumbnailStore?
    var remembered: LivePlatformImage?
    var bringing: (id: LiveThing.ID, asked: Date)?
    var picturePullInterval: Duration = .milliseconds(220)
    var reports: [LiveThing.ID: TiloEngine.LiveReports] = [:]
    var places: [UUID: RegisteredPlace] = [:]
    var mounted: [LiveThing.ID] = []
    var mountingIDs: Set<LiveThing.ID> = [], backgroundFailedIDs: Set<LiveThing.ID> = [], activeLivePictureIDs: Set<LiveThing.ID> = []
    var pendingPromotedPictureIDs: Set<LiveThing.ID> = [], inFlightPictures: Set<LiveThing.ID> = [], queuedPicturePulls: Set<LiveThing.ID> = [], waiting: Set<LiveThing.ID> = []
    var mountingTasks: [LiveThing.ID: Task<Void, Never>] = [:], trailingPicturePulls: [LiveThing.ID: Task<Void, Never>] = [:]
    var lastPicturePullAt: [LiveThing.ID: ContinuousClock.Instant] = [:], lastDiskSaveAt: [LiveThing.ID: ContinuousClock.Instant] = [:]
    var lastLayoutSpecs: [LiveLayoutSpec] = []
    var jsHasDrawing = false
    var pageResetGen: UInt64 = 0, layoutGen: UInt64 = 0, reconcileGen: UInt64 = 0, bringGen: UInt64 = 0
    var closeGenByID: [LiveThing.ID: Int] = [:], bringGenByID: [LiveThing.ID: UInt64] = [:]
    var fetchPicture: (@MainActor (LiveThing.ID, Int) async -> LivePlatformImage?)?
    var showCallCount = 0
    var currentPlan = LayoutPlan()
    var reconcileTask: Task<Void, Never>?, snapshotTask: Task<Void, Never>?
    private var showingNow: Set<LiveThing.ID> = [], tasks: [Task<Void, Never>] = []
    weak var restPlace: LivePlatformView?
    var activePlace: UUID?, workingPlaces: Set<UUID> = [], pendingBring: LiveThing?

    static let minimumSnapshotSide: CGFloat = 40
    private static let comingPatience: TimeInterval = 120

    public init(engine: TiloEngine, thumbnailsDirectory: URL? = nil) {
        self.engine = engine
        self.thumbnailStore = thumbnailsDirectory.map { ThumbnailStore(directory: $0) } ?? (engine.store.isPersistent ? .shared : nil)
        if let store = self.thumbnailStore {
            for (id, data) in store.loadAllData() { if let img = liveImage(from: data) { pictures[id] = img; cachedPreviewIDs.insert(id) } }
        }
        tasks = [
            Task { [weak self] in
                for await _ in NotificationCenter.default.notifications(named: ThumbnailStore.thumbnailsDidForgetNotification) { self?.wipeCachedThumbnails() }
            },
            Task { [weak self] in
                for await (id, size) in engine.contentSizes() {
                    guard let self else { return }
                    if self.sizes[id] != size { self.sizes[id] = size }
                }
            },
            Task { [weak self] in
                for await (id, _) in engine.liveDrawn() {
                    guard let self else { return }
                    if self.activeLivePictureIDs.contains(id) { Task { @MainActor [weak self] in await self?.pullPicture(for: id) } }
                }
            },
            Task { [weak self] in
                for await state in engine.states() {
                    guard let self else { return }
                    if case .open = state { self.pendingBring = nil; if !self.places.isEmpty { self.scheduleReconcile() } }
                    else { self.resetLiveFeeds(markOffline: true) }
                }
            },
            Task { [weak self] in
                for await told in engine.liveReports() {
                    guard let self else { return }
                    self.reports = told
                    for (id, r) in told where r.failed > 0 && !r.mounted && r.mounting == 0 { self.mountFailed(id, waited: false) }
                }
            },
        ]
    }

    deinit {
        tasks.forEach { $0.cancel() }; snapshotTask?.cancel(); reconcileTask?.cancel()
        trailingPicturePulls.values.forEach { $0.cancel() }; mountingTasks.values.forEach { $0.cancel() }
    }

    func setState(_ next: State, for id: LiveThing.ID) { if states[id] != next { states[id] = next } }
    public func state(of thing: LiveThing) -> State { states[thing.id] ?? .asleep }
    func registerWorkingPlace(_ id: UUID) { workingPlaces.insert(id) }
    func unregisterWorkingPlace(_ id: UUID) { workingPlaces.remove(id) }
    var hasWorkingView: Bool { !workingPlaces.isEmpty }
    var isBringing: Bool { !showingNow.isEmpty }

    public func isHolder(_ placeID: UUID, for thing: LiveThing) -> Bool {
        front == thing.id && states[thing.id] == .live && activeGroupID == nil && (activeHolderPlace.map { $0 == placeID } ?? true)
    }

    public func isLivePicture(_ placeID: UUID, for thing: LiveThing) -> Bool {
        states[thing.id] == .livePicture && activeLivePicturePlaces.contains(placeID)
    }

    public func registerPlace(_ place: RegisteredPlace) {
        places[place.placeID] = place
        if place.working { workingPlaces.insert(place.placeID) }
        _ = applyPlanSynchronously(); scheduleReconcile()
    }

    public func updatePlace(_ placeID: UUID, thing: LiveThing? = nil, size: CGSize? = nil, visible: Bool? = nil,
                            working: Bool? = nil, autoBrings: Bool? = nil, frameInGroup: CGRect? = nil) {
        guard var existing = places[placeID] else { return }
        var changed = false
        if let thing, existing.thing != thing { existing.thing = thing; existing.mountKey = thing.id; changed = true }
        if let size, abs(existing.size.width - size.width) >= 1 || abs(existing.size.height - size.height) >= 1 { existing.size = size; changed = true }
        if let visible, existing.visible != visible { existing.visible = visible; changed = true }
        if let working, existing.working != working {
            existing.working = working
            if working { workingPlaces.insert(placeID) } else { workingPlaces.remove(placeID) }
            changed = true
        }
        if let autoBrings, existing.autoBrings != autoBrings { existing.autoBrings = autoBrings; changed = true }
        if let f = frameInGroup {
            let p = existing.frameInGroup ?? .zero
            if abs(p.origin.x - f.origin.x) >= 0.5 || abs(p.origin.y - f.origin.y) >= 0.5
                || abs(p.size.width - f.size.width) >= 0.5 || abs(p.size.height - f.size.height) >= 0.5 {
                existing.frameInGroup = f; changed = true
            }
        }
        guard changed else { return }
        places[placeID] = existing; _ = applyPlanSynchronously(); scheduleReconcile()
    }

    #if os(macOS)
    /// Prioritize every pane of the key window together, including panes also
    /// shown in another window. Changing focus never retries a failed request.
    func focusWorkingPlaces(_ ids: [UUID]) {
        let working = ids.filter { places[$0]?.working == true }
        guard !working.isEmpty else { return }
        let now = Date()
        for id in working { places[id]?.lastPressedAt = now }
        _ = applyPlanSynchronously(); scheduleReconcile()
    }
    #endif

    public func pressPlace(_ placeID: UUID) {
        guard var place = places[placeID] else { return }
        place.lastPressedAt = Date(); places[placeID] = place; backgroundFailedIDs.remove(place.thing.id)
        if case .failed = states[place.thing.id] { setState(.asleep, for: place.thing.id); troubles[place.thing.id] = nil }
        else if states[place.thing.id] == .offline { setState(.asleep, for: place.thing.id) }
        _ = applyPlanSynchronously(); scheduleReconcile()
    }

    public func unregisterPlace(_ placeID: UUID) {
        let removed = places.removeValue(forKey: placeID); workingPlaces.remove(placeID)
        if activeHolderPlace == placeID { activeHolderPlace = nil }
        if activePlace == placeID { activePlace = nil }
        if removed != nil { scheduleReconcile() }
    }

    func isPending(_ thing: LiveThing) -> Bool { pendingBring?.id == thing.id }
    func isShowingCachedPreview(of thing: LiveThing) -> Bool { cachedPreviewIDs.contains(thing.id) && pictures[thing.id] != nil }

    public func wants(_ thing: LiveThing) {
        guard case .open = engine.state else {
            pendingBring = thing; _ = waiting.remove(thing.id); showing(id: thing.id, false)
            states[thing.id] = .offline; troubles[thing.id] = nil; return
        }
        pendingBring = nil; bringing = (thing.id, Date())
        if states[thing.id] != .live { states[thing.id] = .loading }
        troubles[thing.id] = nil
    }

    func isComing(_ thing: LiveThing) -> Bool {
        bringing.map { $0.id == thing.id && Date().timeIntervalSince($0.asked) < Self.comingPatience } ?? false
    }

    func waitingFor(_ thing: LiveThing) async {
        _ = await withTaskGroup(of: Bool.self) { group in
            for (ms, done) in [(50, { @MainActor (s: LiveStage) in !s.isComing(thing) }), (100, { @MainActor (s: LiveStage) in !s.waiting.contains(thing.id) })] {
                group.addTask { [weak self] in
                    while !Task.isCancelled {
                        try? await Task.sleep(for: .milliseconds(ms))
                        guard let self else { return false }
                        if await done(self) { return true }
                    }
                    return false
                }
            }
            _ = await group.next(); group.cancelAll(); return true
        }
    }

    func isShowing(_ thing: LiveThing) -> Bool { showingNow.contains(thing.id) }
    func wanted(_ thing: LiveThing) -> Bool { waiting.insert(thing.id).inserted }

    func showing(id: LiveThing.ID, _ on: Bool) {
        var now = showingNow; if on { now.insert(id) } else { now.remove(id) }
        guard now != showingNow else { return }
        showingNow = now; objectWillChange.send()
    }
}
