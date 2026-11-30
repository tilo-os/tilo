import CoreGraphics
import Foundation
import ShellCore
import WebKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

extension LiveStage {
    private func assign<T: Equatable>(_ target: inout T, _ value: T) { if target != value { target = value } }
    private func finishBringing(_ id: LiveThing.ID) { showing(id: id, false); if bringing?.id == id { bringing = nil } }
    private func parkEngine(goHome: Bool = false) {
        lastLayoutSpecs.removeAll(); jsHasDrawing = false; engine.rest()
        if goHome || activeLivePictureIDs.isEmpty { engine.setSeen(false) }
        if goHome { home() }
    }

    private func cancelMountAndPictureTasks() {
        trailingPicturePulls.values.forEach { $0.cancel() }; trailingPicturePulls.removeAll()
        mountingTasks.values.forEach { $0.cancel() }; mountingTasks.removeAll()
        mountingIDs.removeAll(); inFlightPictures.removeAll(); queuedPicturePulls.removeAll()
        lastPicturePullAt.removeAll(); pendingPromotedPictureIDs.removeAll(); activeLivePictureIDs.removeAll()
        if !activeLivePicturePlaces.isEmpty { activeLivePicturePlaces.removeAll() }
    }

    func resetLiveFeeds(markOffline: Bool) {
        pageResetGen &+= 1; closeGenByID.removeAll(); assign(&supportsLivePicture, true)
        layoutGen &+= 1; reconcileGen &+= 1
        snapshotTask?.cancel(); snapshotTask = nil; reconcileTask?.cancel(); reconcileTask = nil
        cancelMountAndPictureTasks()
        mounted.removeAll(); backgroundFailedIDs.removeAll(); lastLayoutSpecs.removeAll()
        jsHasDrawing = false; currentPlan = LayoutPlan(); remembered = nil; bringing = nil
        if markOffline {
            for (id, cur) in states where cur == .live || cur == .livePicture { setState(.offline, for: id) }
            if let front { setState(.offline, for: front) }
        }
        assign(&front, nil); assign(&activeHolderPlace, nil); assign(&activeGroupID, nil); activePlace = nil
    }

    public func wipeCachedThumbnails() {
        pageResetGen &+= 1; layoutGen &+= 1; cancelMountAndPictureTasks()
        lastDiskSaveAt.removeAll(); pictures.removeAll(); cachedPreviewIDs.removeAll()
        remembered = nil; thumbnailStore?.removeAll(notify: false)
    }

    public func storeThumbnail(_ image: LivePlatformImage, for id: LiveThing.ID) {
        saveThumbnail(image, pngData: nil, throttle: false, for: id)
    }

    private func saveThumbnail(_ image: LivePlatformImage, pngData: Data?, throttle: Bool, for id: LiveThing.ID) {
        guard image.size.width >= Self.minimumSnapshotSide, image.size.height >= Self.minimumSnapshotSide else { return }
        pictures[id] = image; cachedPreviewIDs.remove(id)
        let now = ContinuousClock.now
        guard let store = thumbnailStore, !throttle || (lastDiskSaveAt[id].map({ now - $0 >= .seconds(2) }) ?? true) else { return }
        if let bytes = pngData.flatMap({ $0.isEmpty ? nil : $0 }) ?? livePNGData(from: image) {
            lastDiskSaveAt[id] = now; store.save(id: id, data: bytes)
        }
    }

    var canCaptureSnapshot: Bool { Self.canCaptureSnapshot(view: engine.view, restPlace: restPlace) }
    static func canCaptureSnapshot(view: LivePlatformView, restPlace: LivePlatformView?) -> Bool {
        view.window != nil && (restPlace == nil || view.superview !== restPlace)
            && view.bounds.width >= minimumSnapshotSide && view.bounds.height >= minimumSnapshotSide
    }

    private func captureSnapshot() async -> LivePlatformImage? {
        guard canCaptureSnapshot, let pic = try? await engine.view.takeSnapshot(configuration: nil),
              pic.size.width >= Self.minimumSnapshotSide, pic.size.height >= Self.minimumSnapshotSide else { return nil }
        return pic
    }

    func scheduleSnapshot(for id: LiveThing.ID, delay: Duration = .milliseconds(600)) {
        snapshotTask?.cancel()
        snapshotTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self, self.front == id, self.states[id] == .live, self.canCaptureSnapshot,
                  let pic = await self.captureSnapshot(), !Task.isCancelled, self.front == id, self.states[id] == .live else { return }
            self.storeThumbnail(pic, for: id)
        }
    }

    private func bumpMountedLRU(_ id: LiveThing.ID) { mounted.removeAll { $0 == id }; mounted.append(id) }

    @discardableResult
    func applyPlanSynchronously() -> LayoutPlan? {
        if !workingPlaces.subtracting(places.keys).isEmpty, places.values.allSatisfy({ !$0.working }) { return nil }
        let plan = Self.arrange(places: Array(places.values), mountedOrder: mounted, drawingBudget: drawingBudget,
                                keptMountLimit: keptMountLimit, hidesInlineBehindWorking: hidesInlineBehindWorking,
                                supportsLivePicture: supportsLivePicture)
        currentPlan = plan
        guard case .open = engine.state else {
            if !plan.activePanes.isEmpty {
                if let fid = plan.activePanes.first?.placeID, let fp = places[fid] { pendingBring = fp.thing }
                for pane in plan.activePanes where states[pane.id] != .live { setState(.offline, for: pane.id) }
            } else if let hid = plan.holder, let p = places[hid], p.working || p.lastPressedAt != nil || p.autoBrings {
                pendingBring = p.thing
                if states[p.thing.id] != .live { setState(.offline, for: p.thing.id) }
            }
            return nil
        }
        pendingBring = nil
        if (activeHolderPlace != plan.holder || activeGroupID != plan.activeGroupID) && (activeHolderPlace != nil || activeGroupID != nil) { putKeyboardAway() }

        let newPicPlaces = Set(plan.livePicturePlaces), newPicIDs = Set(plan.livePicturePlaces.compactMap { places[$0]?.thing.id })
        let activePaneIDs = Set(plan.activePanes.map(\.id))
        let newlyPromoted = newPicIDs.subtracting(activeLivePictureIDs)
        if !newlyPromoted.isEmpty { pendingPromotedPictureIDs.formUnion(newlyPromoted) }
        assign(&activeLivePicturePlaces, newPicPlaces); activeLivePictureIDs = newPicIDs

        if !plan.activePanes.isEmpty {
            assign(&activeGroupID, plan.activeGroupID); assign(&activeHolderPlace, plan.holder); activePlace = plan.holder
            if let primary = plan.activePanes.first { assign(&front, primary.id) }
            for pane in plan.activePanes where mounted.contains(pane.id) {
                bumpMountedLRU(pane.id); setState(.live, for: pane.id); cachedPreviewIDs.remove(pane.id)
            }
        } else if let hp = plan.holder.flatMap({ places[$0] }) {
            assign(&activeGroupID, nil); assign(&activeHolderPlace, hp.placeID); activePlace = hp.placeID
            if mounted.contains(hp.thing.id) {
                bumpMountedLRU(hp.thing.id); assign(&front, hp.thing.id)
                setState(.live, for: hp.thing.id); cachedPreviewIDs.remove(hp.thing.id)
            } else if front != hp.thing.id { assign(&front, nil) }
        } else {
            assign(&activeGroupID, nil); assign(&activeHolderPlace, nil); activePlace = nil; assign(&front, nil)
        }

        for id in newPicIDs where mounted.contains(id) { setState(.livePicture, for: id); cachedPreviewIDs.remove(id) }
        for id in plan.pausedMountIDs where !activePaneIDs.contains(id) && front != id && (states[id] == .live || states[id] == .livePicture) { setState(.asleep, for: id) }
        for (id, cur) in states where cur == .livePicture && !newPicIDs.contains(id) && !activePaneIDs.contains(id) && front != id { setState(.asleep, for: id) }
        return plan
    }

    func scheduleReconcile() {
        reconcileGen &+= 1
        let targetGen = reconcileGen, previous = reconcileTask
        reconcileTask = Task { @MainActor [weak self] in
            await previous?.value
            guard let self, !Task.isCancelled, self.reconcileGen == targetGen else { return }
            await self.reconcile(generation: targetGen)
        }
    }

    public func waitUntilSettled(_ id: LiveThing.ID) async {
        if let t = reconcileTask { await t.value }
        if let t = mountingTasks[id] { await t.value }
        if let t = reconcileTask { await t.value }
    }

    func reconcile(generation: UInt64? = nil) async {
        let activeGen = generation ?? reconcileGen, startResetGen = pageResetGen
        guard let plan = applyPlanSynchronously() else { return }
        if plan.specs != lastLayoutSpecs {
            layoutGen &+= 1; lastLayoutSpecs = plan.specs
            await engine.layout(plan.specs)
            guard pageResetGen == startResetGen, reconcileGen == activeGen else { return }
        }
        if plan.holder != nil || !plan.activePanes.isEmpty || !plan.livePicturePlaces.isEmpty {
            jsHasDrawing = true; engine.setSeen(true)
        } else if jsHasDrawing { parkEngine(goHome: true) }

        let promoted = pendingPromotedPictureIDs; pendingPromotedPictureIDs.removeAll()
        for id in activeLivePictureIDs where mounted.contains(id) && (promoted.contains(id) || pictures[id] == nil) {
            Task { @MainActor [weak self] in await self?.pullPicture(for: id, immediate: true) }
        }
        if !plan.activePanes.isEmpty {
            for pane in plan.activePanes { if let p = places[pane.placeID] { ensureMounted(p.thing, asHolder: true) } }
        } else if let hp = plan.holder.flatMap({ places[$0] }) { ensureMounted(hp.thing, asHolder: true) }
        for pid in plan.livePicturePlaces { if let p = places[pid] { ensureMounted(p.thing, asHolder: false) } }

        for evictID in plan.closeMountIDs {
            guard pageResetGen == startResetGen, reconcileGen == activeGen else { break }
            guard !isThingActiveInPlan(evictID), !activeLivePictureIDs.contains(evictID), !mountingIDs.contains(evictID) else { continue }
            clearTracking(for: evictID)
            if states[evictID] == .live || states[evictID] == .livePicture { setState(.asleep, for: evictID) }
            await engine.close(live: evictID)
        }
    }

    private func isThingActiveInPlan(_ id: LiveThing.ID) -> Bool {
        currentPlan.activePanes.contains { $0.id == id } || currentPlan.holder.flatMap { places[$0]?.thing.id } == id
    }

    private func clearTracking(for id: LiveThing.ID) {
        closeGenByID[id, default: 0] += 1; mounted.removeAll { $0 == id }
        trailingPicturePulls.removeValue(forKey: id)?.cancel()
        lastPicturePullAt[id] = nil; inFlightPictures.remove(id); queuedPicturePulls.remove(id)
    }

    private func mountedPayload(for thing: LiveThing) -> TiloEngine.Mounted {
        switch thing.content {
        case .record(let app, let record): .record(app: app, record: record)
        case .messageView(let message, let conversation): .messageView(message: message, conversation: conversation)
        }
    }

    private func closeIfClosedDuringMount(_ id: LiveThing.ID, startCloseGen: Int) async -> Bool {
        guard closeGenByID[id, default: 0] != startCloseGen else { return false }
        if !mountingIDs.contains(id), !mounted.contains(id) { await engine.close(live: id) }
        return true
    }

    private func handleMountError(_ error: Error, thing: LiveThing, isHolder: Bool, stillValid: @escaping () -> Bool) async {
        guard stillValid() else { return }
        switch error {
        case TiloEngine.Problem.refused(let code, let reason):
            if isHolder {
                let isOffered = await offered(thing, refusedAs: code)
                guard stillValid() else { return }
                troubles[thing.id] = isOffered ? .notShown : .notOffered; setState(.failed(reason), for: thing.id)
            } else { backgroundFailedIDs.insert(thing.id); troubles[thing.id] = nil; setState(.asleep, for: thing.id) }
        case TiloEngine.Problem.notOpen:
            if isHolder { pendingBring = thing }
            setState(.offline, for: thing.id); troubles[thing.id] = nil
        default:
            if isHolder { troubles[thing.id] = .notShown; setState(.failed(""), for: thing.id) }
            else { backgroundFailedIDs.insert(thing.id); troubles[thing.id] = nil; setState(.asleep, for: thing.id) }
        }
    }

    private func ensureMounted(_ thing: LiveThing, asHolder: Bool) {
        guard !mounted.contains(thing.id), !mountingIDs.contains(thing.id) else { return }
        if case .failed = states[thing.id] { return }
        if !asHolder && backgroundFailedIDs.contains(thing.id) { return }
        mountingIDs.insert(thing.id); showing(id: thing.id, true); setState(.loading, for: thing.id); troubles[thing.id] = nil
        let what = mountedPayload(for: thing), startResetGen = pageResetGen, startCloseGen = closeGenByID[thing.id, default: 0]
        mountingTasks[thing.id] = Task { @MainActor [weak self] in
            guard let self else { return }
            let sameGen = { self.pageResetGen == startResetGen && self.closeGenByID[thing.id, default: 0] == startCloseGen }
            defer { if sameGen() { self.mountingIDs.remove(thing.id); self.mountingTasks.removeValue(forKey: thing.id); self.showing(id: thing.id, false) } }
            do {
                guard sameGen() else { return }
                self.showCallCount += 1
                try await self.engine.show(live: thing.id, what, bringToFront: false)
                guard self.pageResetGen == startResetGen, await !self.closeIfClosedDuringMount(thing.id, startCloseGen: startCloseGen) else { return }
                self.backgroundFailedIDs.remove(thing.id); self.bumpMountedLRU(thing.id); self.cachedPreviewIDs.remove(thing.id)
                if self.supportsLivePicture != self.engine.supportsLivePicture {
                    self.supportsLivePicture = self.engine.supportsLivePicture
                    _ = self.applyPlanSynchronously(); self.scheduleReconcile()
                }
                let latestSpecs = self.currentPlan.specs; self.lastLayoutSpecs = latestSpecs
                await self.engine.layout(latestSpecs)
                guard self.pageResetGen == startResetGen, await !self.closeIfClosedDuringMount(thing.id, startCloseGen: startCloseGen) else { return }
                let stillPane = self.currentPlan.activePanes.contains { $0.id == thing.id }
                let stillSingle = self.currentPlan.holder.flatMap { self.places[$0]?.thing.id } == thing.id
                if stillPane || stillSingle {
                    if stillSingle || self.currentPlan.activePanes.first?.id == thing.id { self.assign(&self.front, thing.id) }
                    self.setState(.live, for: thing.id); self.jsHasDrawing = true; self.engine.setSeen(true)
                    if !stillPane { self.scheduleSnapshot(for: thing.id, delay: .milliseconds(600)) }
                } else if self.supportsLivePicture && self.activeLivePictureIDs.contains(thing.id) {
                    self.setState(.livePicture, for: thing.id); self.jsHasDrawing = true; self.engine.setSeen(true)
                    await self.pullPicture(for: thing.id, immediate: true)
                } else { self.setState(.asleep, for: thing.id) }
            } catch {
                await self.handleMountError(error, thing: thing, isHolder: asHolder || self.isThingActiveInPlan(thing.id), stillValid: sameGen)
            }
        }
    }

    private func scheduleTrailingPicturePull(for id: LiveThing.ID, after delay: Duration) {
        guard trailingPicturePulls[id] == nil else { return }
        trailingPicturePulls[id] = Task { @MainActor [weak self] in
            if delay > .zero { try? await Task.sleep(for: delay) }
            guard !Task.isCancelled, let self else { return }
            self.trailingPicturePulls.removeValue(forKey: id)
            await self.pullPicture(for: id, immediate: true)
        }
    }

    func pullPicture(for id: LiveThing.ID, immediate: Bool = false) async {
        guard activeLivePictureIDs.contains(id), mounted.contains(id) else { return }
        if inFlightPictures.contains(id) { queuedPicturePulls.insert(id); return }
        if !immediate, picturePullInterval > .zero, let last = lastPicturePullAt[id] {
            let elapsed = ContinuousClock.now - last
            if elapsed < picturePullInterval { scheduleTrailingPicturePull(for: id, after: picturePullInterval - elapsed); return }
        }
        trailingPicturePulls.removeValue(forKey: id)?.cancel()
        inFlightPictures.insert(id); lastPicturePullAt[id] = .now
        let startResetGen = pageResetGen, startCloseGen = closeGenByID[id, default: 0]
        let fetched: (LivePlatformImage, Data?)? = if let fetchPicture {
            await fetchPicture(id, pictureMaxPx).map { ($0, nil) }
        } else {
            await engine.picture(live: id, maxPx: pictureMaxPx).map { ($0.image, $0.pngData) }
        }
        guard pageResetGen == startResetGen, closeGenByID[id, default: 0] == startCloseGen else { return }
        inFlightPictures.remove(id)
        let hadQueued = queuedPicturePulls.remove(id) != nil
        if activeLivePictureIDs.contains(id), mounted.contains(id), let (image, png) = fetched {
            saveThumbnail(image, pngData: png, throttle: true, for: id)
        }
        if hadQueued, activeLivePictureIDs.contains(id), mounted.contains(id) {
            let delay: Duration = (picturePullInterval > .zero ? lastPicturePullAt[id] : nil).map {
                let elapsed = ContinuousClock.now - $0; return elapsed < picturePullInterval ? picturePullInterval - elapsed : .zero
            } ?? .zero
            scheduleTrailingPicturePull(for: id, after: delay)
        }
    }

    func flushThumbnails() async { await thumbnailStore?.flush() }

    func picture(of thing: LiveThing) -> LivePlatformImage? {
        if let existing = pictures[thing.id] { return existing }
        if let data = thumbnailStore?.loadData(id: thing.id), let image = liveImage(from: data) {
            pictures[thing.id] = image; cachedPreviewIDs.insert(thing.id); return image
        }
        return (isShowing(thing) || states[thing.id] == .loading) ? remembered : nil
    }

    func tookPicture() {
        guard remembered == nil, canCaptureSnapshot else { return }
        Task { [weak self] in
            guard let self, let pic = await self.captureSnapshot(), self.remembered == nil else { return }
            self.remembered = pic
        }
    }

    public func bring(_ thing: LiveThing) async { await bring(thing, for: nil) }

    func bring(_ thing: LiveThing, for place: UUID?) async {
        if let regID = place.flatMap({ places[$0] != nil ? $0 : nil }) ?? places.values.first(where: { $0.thing.id == thing.id })?.placeID {
            pressPlace(regID); await waitUntilSettled(thing.id); return
        }
        guard case .open = engine.state else {
            pendingBring = thing; finishBringing(thing.id)
            if states[thing.id] != .live { setState(.offline, for: thing.id) }
            return
        }
        pendingBring = nil
        if front == thing.id, states[thing.id] == .live {
            if let place { if activeHolderPlace != place { putKeyboardAway() }; activePlace = place; activeHolderPlace = place }
            finishBringing(thing.id); return
        }
        snapshotTask?.cancel(); snapshotTask = nil; bringGen &+= 1
        let gen = bringGen, startResetGen = pageResetGen, startCloseGen = closeGenByID[thing.id, default: 0]
        bringGenByID[thing.id] = gen
        if let place { if activeHolderPlace != place { putKeyboardAway() }; activePlace = place; activeHolderPlace = place }
        showing(id: thing.id, true); mountingIDs.insert(thing.id)
        let stillValid = { self.bringGen == gen && self.pageResetGen == startResetGen && self.closeGenByID[thing.id, default: 0] == startCloseGen }
        defer {
            if pageResetGen == startResetGen, closeGenByID[thing.id, default: 0] == startCloseGen {
                mountingIDs.remove(thing.id)
                if bringGenByID[thing.id] == gen {
                    finishBringing(thing.id)
                    if states[thing.id] == .loading && front != thing.id { setState(.asleep, for: thing.id) }
                }
            }
        }
        if let before = front, before != thing.id { await sleep(before) }
        guard stillValid() else { return }
        tookPicture(); setState(.loading, for: thing.id); troubles[thing.id] = nil
        do {
            showCallCount += 1
            try await engine.show(live: thing.id, mountedPayload(for: thing))
            guard pageResetGen == startResetGen, await !closeIfClosedDuringMount(thing.id, startCloseGen: startCloseGen) else { return }
            assign(&supportsLivePicture, engine.supportsLivePicture)
            guard gen == bringGen else { return }
            bumpMountedLRU(thing.id); front = thing.id; cachedPreviewIDs.remove(thing.id)
            setState(.live, for: thing.id); finishBringing(thing.id)
            jsHasDrawing = true; engine.setSeen(true); scheduleSnapshot(for: thing.id, delay: .milliseconds(600))
            if !places.isEmpty { scheduleReconcile() }
        } catch { await handleMountError(error, thing: thing, isHolder: true, stillValid: stillValid) }
    }

    func mountFailed(_ id: LiveThing.ID, waited: Bool) {
        finishBringing(id)
        guard states[id] == .loading else { return }
        troubles[id] = ((reports[id]?.refused ?? 0) > 0 && !waited) ? .notOffered : .notShown; states[id] = .failed("")
    }

    private func offered(_ thing: LiveThing, refusedAs code: String) async -> Bool {
        guard code == "unknown_action", case .messageView(let message, _) = thing.content else { return true }
        return ((try? await engine.actions()) ?? []).contains { a in
            guard a["view"]?["id"]?.string == "view", let opens = a["view"]?["open_action"]?.string else { return false }
            return opens == a["address"]?["action"]?.string && (a["address"]?["resource"]?.string ?? "").hasSuffix("/messages/\(message)")
        }
    }

    public func close(_ id: LiveThing.ID) async {
        snapshotTask?.cancel(); snapshotTask = nil
        if front == id, activeGroupID == nil, let pic = await captureSnapshot() { storeThumbnail(pic, for: id) }
        reconcileGen &+= 1; layoutGen &+= 1; clearTracking(for: id)
        backgroundFailedIDs.remove(id); mountingIDs.remove(id); mountingTasks.removeValue(forKey: id)
        pendingPromotedPictureIDs.remove(id); activeLivePictureIDs.remove(id); lastDiskSaveAt[id] = nil
        lastLayoutSpecs.removeAll { $0.id == id }; finishBringing(id); _ = waiting.remove(id)
        var sentRest = false
        if front == id {
            front = nil
            if activeGroupID == nil { parkEngine(); sentRest = true }
        }
        await engine.close(live: id)
        sizes[id] = nil; states[id] = nil
        if sentRest || !places.isEmpty || jsHasDrawing { scheduleReconcile() }
    }

    public func rest(_ id: LiveThing.ID) async { await rest(id, from: nil) }

    func rest(_ id: LiveThing.ID, from place: UUID?) async {
        if let place, let active = activePlace, active != place { return }
        guard front == id else { return }
        activePlace = nil; activeHolderPlace = nil; showing(id: id, false)
        await sleep(id); parkEngine(goHome: true)
        if !places.isEmpty { scheduleReconcile() }
    }

    private func sleep(_ id: LiveThing.ID) async {
        snapshotTask?.cancel(); snapshotTask = nil
        if let pic = await captureSnapshot() { storeThumbnail(pic, for: id) }
        if front == id { front = nil }
        states[id] = .asleep
    }
}
