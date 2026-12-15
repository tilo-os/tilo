#if os(macOS)
import AppKit
import AssistantCore
import AssistantMacContext
import Observation

/// Transient evidence for one handoff. The panel owns this object and clears
/// it with the draft. Text and native pixels have independent permissions.
@MainActor @Observable
package final class DesktopWindowContext {
    package enum Mode: String, CaseIterable {
        case image, window, nearby
        var title: String {
            switch self {
            case .image: "Image only"
            case .window: "This window"
            case .nearby: "Nearby apps"
            }
        }
    }

    private static let key = "AssistantWindowTextScope"
    package private(set) var mode: Mode = .image
    private(set) var sources: [CaptureWindow] = []
    private(set) var readings: [CGWindowID: MacWindowReading] = [:]
    private(set) var excluded = Set<CGWindowID>()
    private(set) var reading = Set<CGWindowID>()
    private(set) var needsAccess = false
    private(set) var requestedAccess = false
    private(set) var needsScreenAccess = false
    private(set) var imagePending = false
    private(set) var includesImage = false
    private(set) var region: CGRect?
    private(set) var recognized = false
    private(set) var recognizing = false
    private(set) var recognitionFailed = false
    private var frame: WindowSnapshot.Frame?
    private var croppedThumbnail: CGImage?
    @ObservationIgnored private var capture: WindowSnapshot?
    private(set) var revision: UInt64 = 0
    @ObservationIgnored private var candidates: [CaptureWindow]?
    @ObservationIgnored private var tasks: [CGWindowID: Task<Void, Never>] = [:]
    @ObservationIgnored private var frameTask: Task<Void, Never>?
    @ObservationIgnored private var timeout: Task<Void, Never>?
    @ObservationIgnored private var nearbyCheck: Task<Void, Never>?
    @ObservationIgnored private var nearbyResults: [CGWindowID: MacWindowReading] = [:]
    @ObservationIgnored private var save: (Mode) -> Void = { _ in }
    @ObservationIgnored var trusted: @MainActor () -> Bool = { MacWindowReader.allowed }
    @ObservationIgnored var request: @MainActor () -> Void = MacWindowReader.requestAccess
    @ObservationIgnored var screenAccess: @MainActor () -> Bool = { CGPreflightScreenCaptureAccess() }
    @ObservationIgnored var read: @Sendable (CaptureWindow) async -> MacWindowReading = MacWindowReader.read
    @ObservationIgnored var captureFrame: @Sendable (CaptureWindow) async throws -> WindowSnapshot.Frame = WindowSnapshot.captureFrame
    @ObservationIgnored var recognizeText: @Sendable (WindowSnapshot.Frame, CGRect?, CaptureWindow) async -> MacWindowReading = {
        await $0.recognize(region: $1, window: $2)
    }
    @ObservationIgnored var visible: (@MainActor (WindowSnapshot) -> [CaptureWindow])?

    func restore(from preferences: UserDefaults) {
        mode = preferences.string(forKey: Self.key).flatMap(Mode.init(rawValue:)) ?? .image
        save = { mode in preferences.set(mode.rawValue, forKey: Self.key) }
    }

    private var primary: CaptureWindow? { capture?.sources.first }
    private var checkingPrimary: Bool { primary.map { reading.contains($0.id) } ?? false }
    var image: CGImage? { checkingPrimary && !recognizing ? nil : frame?.original }
    var thumbnail: CGImage? { image == nil ? nil : region == nil ? frame?.thumbnail : croppedThumbnail }
    var pending: Bool { capture?.live == true ? checkingPrimary : !reading.isEmpty }
    var canShare: Bool { includesImage || !selected.isEmpty }
    var preparedPNG: Data? {
        guard includesImage, region == nil, let capture, !capture.live, !capture.png.isEmpty else { return nil }
        return capture.png
    }

    /// Check again at the point of transfer, including when creating a new
    /// chat took place after encoding the attachment.
    var validImageApproval: Bool {
        guard let capture, includesImage, !checkingPrimary, !Task.isCancelled else { return false }
        if !capture.live { return frame != nil || preparedPNG != nil }
        guard let primary, primary.sharing == .available, frame != nil, screenAccess(), !excluded.contains(primary.id),
              !primary.protected, readings[primary.id]?.blocksImage != true else { return false }
        return currentWindows(capture, nearby: false).contains(primary)
    }

    var selected: [WindowContext] {
        let included = sources.compactMap { window -> WindowContext? in
            guard !excluded.contains(window.id), !window.protected, window.eligible,
                  let result = readings[window.id], var context = result.context,
                  context.primary == window.primary else { return nil }
            if case .ready(_, let partial) = result { context.partial = context.partial || partial }
            context.pictured = includesImage && window.primary
            return context
        }
        return WindowContext.reviewed(included)
    }

    func reviewedText(for window: CaptureWindow) -> WindowContext? {
        guard let text = readings[window.id]?.context else { return nil }
        return selected.first { $0.isExcerpt(of: text) }
    }

    var summary: String {
        if recognizing { return "Recognizing text on this Mac…" }
        if checkingPrimary { return "Reading window text…" }
        let count = selected.count
        if count > 1 { return (includesImage ? "Image and text" : "Text") + " from \(count) windows" }
        if count == 1 {
            if includesImage { return "Image and text" }
            return recognized ? "Text recognized on this Mac" : "Window text only"
        }
        if includesImage { return region == nil ? "Image only" : "Selected image area only" }
        if imagePending { return "Preparing preview…" }
        if image != nil { return "Review to include an image" }
        if needsAccess { return "Accessibility is off" }
        if needsScreenAccess { return "Screen Recording is off" }
        return "No window content selected"
    }

    func caption(for pictured: String) -> String {
        let windows = selected
        if windows.isEmpty, includesImage, region == nil, !pending {
            return "\(pictured)  ·  This window only"
        }
        let others = windows.filter { !$0.primary }.map(\.application)
        guard !others.isEmpty else { return "\(pictured)  ·  \(summary)" }
        let apps = others.joined(separator: ", ")
        if !windows.contains(where: \.primary) && !includesImage { return "Text from \(apps)" }
        return "\(pictured)  ·  Also using \(apps)"
    }

    func choose(_ next: Mode) {
        guard !recognizing, next != mode else { return }
        if next == .image, checkingPrimary || (frame == nil && preparedPNG == nil) { return }
        revision &+= 1
        mode = next
        // A handoff must opt into neighboring apps again each time.
        if capture?.live != true { save(next) }
        if next == .image { setIncludesImage(true) }
        refresh()
    }

    func attach(_ snapshot: WindowSnapshot) {
        clear()
        capture = snapshot
        if let primary, primary.protected || !primary.eligible || !primary.primary {
            sources = [primary]
            readings[primary.id] = .protected
            return
        }
        if snapshot.live {
            mode = .window
            needsScreenAccess = primary?.sharing != .available || !screenAccess()
        } else {
            frame = WindowSnapshot.Frame(png: snapshot.png)
            includesImage = !snapshot.png.isEmpty
        }
        refresh()
        if snapshot.live, !needsScreenAccess, let primary, readings[primary.id] != .unavailable {
            startFrame(primary)
        }
    }

    /// Returning from Settings can withdraw either grant. Only remove data
    /// here. A newly granted permission never causes a fresh screen capture.
    func checkPermissions() {
        guard capture?.live == true else { return }
        if !needsScreenAccess && !screenAccess() {
            needsScreenAccess = true
            discardFrame()
            if mode == .image { mode = .window }
        }
        guard !needsAccess, !trusted() else { return }
        needsAccess = true
        if recognized, let primary {
            cancelNeighbors()
            sources = [primary]
            readings = readings.filter { $0.key == primary.id }
        } else if !sources.isEmpty || checkingPrimary {
            cancel()
            readings = [:]
            sources = []
            discardFrame()
        }
    }

    /// Finalize just the choices visible at Return. Never append a neighbor
    /// that finishes reading during an encode or after authorization.
    func validatedSelection() -> [WindowContext] {
        cancelNeighbors()
        let displayed = selected
        checkPermissions()
        guard let capture, !displayed.isEmpty else { return [] }
        let current = currentWindows(capture)
        let access = trusted()
        for window in sources where readings[window.id]?.context != nil {
            let authorized = recognized && window.primary ? screenAccess() : access
            guard current.contains(window), authorized else {
                readings[window.id] = authorized ? .unavailable : .permission
                if window.primary && capture.live { discardFrame() }
                continue
            }
        }
        // If a neighbor vanished, its unused budget cannot make a longer
        // undisclosed slice of another document eligible for this request.
        let allowed = selected
        return displayed.filter { shown in allowed.contains { shown.pictured == $0.pictured && shown.isExcerpt(of: $0) } }
    }

    /// An explicitly requested independent check. A matching title alone
    /// cannot choose between two documents, and a crop can never authorize
    /// taking another screenshot. No result of this read enters the draft.
    func verify(_ approved: WindowContext) async -> Bool {
        guard let capture, !checkingPrimary, !Task.isCancelled else { return false }
        let matches = sources.filter { reviewedText(for: $0) == approved }
        guard matches.count == 1, let window = matches.first, let original = readings[window.id],
              !window.protected, window.eligible, !excluded.contains(window.id) else { return false }
        let generation = revision
        let localOCR = recognized && window.primary
        let crop = region
        func permitted() -> Bool {
            !Task.isCancelled && revision == generation && self.capture?.id == capture.id &&
                (!approved.pictured || (includesImage && (!capture.live || screenAccess()))) &&
                (localOCR ? recognized && region == crop && screenAccess() : trusted()) &&
                currentWindows(capture, nearby: !window.primary).contains(window)
        }
        guard permitted() else { return false }
        let fresh: MacWindowReading
        if localOCR {
            guard let frame else { return false }
            fresh = await recognizeText(frame, crop, window)
        } else {
            fresh = await read(window)
        }
        return permitted() && fresh == original && readings[window.id] == original &&
            reviewedText(for: window) == approved
    }

    func takeSelection() -> [WindowContext] {
        defer { clear() }
        return validatedSelection()
    }

    func setIncludesImage(_ include: Bool) {
        guard include != includesImage else { return }
        revision &+= 1
        if !include { includesImage = false; return }
        guard image != nil || preparedPNG != nil else { return }
        if let primary, excluded.contains(primary.id) || readings[primary.id]?.blocksImage == true { return }
        includesImage = true
    }

    func setRegion(_ requested: CGRect?) {
        guard let frame else { return }
        let next = try? frame.region(requested)
        guard next != nil || requested == nil else { includesImage = false; return }
        let crop = requested == nil ? nil : next
        guard crop != region else { return }
        revision &+= 1
        region = crop
        croppedThumbnail = crop.flatMap { frame.thumbnail(region: $0) }
        includesImage = false
        discardRecognition()
    }

    var canRecognize: Bool {
        guard let primary, capture?.live == true, image != nil, !checkingPrimary, !recognized,
              !excluded.contains(primary.id), readings[primary.id]?.blocksImage != true else { return false }
        return true
    }

    /// A canvas might expose only its controls to AX. Choosing local OCR
    /// replaces the app's text only when the reviewed area yielded a result.
    func recognize() {
        guard canRecognize, let capture, let frame, let primary, screenAccess(),
              currentWindows(capture, nearby: false).contains(primary) else { return }
        if mode == .image { mode = .window; needsAccess = !trusted() }
        if sources.isEmpty { sources = [primary] }
        revision &+= 1
        recognitionFailed = false
        recognizing = true
        reading.insert(primary.id)
        tasks[primary.id] = Task { [weak self, recognizeText, region] in
            guard !Task.isCancelled else { return }
            let result = await recognizeText(frame, region, primary)
            guard !Task.isCancelled, let self, self.capture?.id == capture.id, self.region == region,
                  !self.excluded.contains(primary.id) else { return }
            self.tasks[primary.id] = nil
            self.reading.remove(primary.id)
            self.finishReadsIfIdle()
            self.recognizing = false
            self.checkPermissions()
            guard self.frame != nil, self.screenAccess() else { return }
            guard self.currentWindows(capture, nearby: false).contains(primary) else {
                self.discardFrame()
                self.readings[primary.id] = .unavailable
                return
            }
            if result.blocksImage { self.discardFrame() }
            if result.context != nil || result == .protected {
                self.recognized = result.context != nil
                self.readings[primary.id] = result
            } else {
                self.recognitionFailed = true
                if self.readings[primary.id] == nil { self.readings[primary.id] = result }
            }
        }
        limitReads()
    }

    func useAppText() {
        guard let capture, let primary, !excluded.contains(primary.id), recognized, trusted() else { return }
        revision &+= 1
        discardRecognition()
        start(primary, visible: currentWindows(capture, nearby: false))
    }

    private func discardRecognition() {
        if let primary, recognizing || recognized {
            stop(primary.id)
            if recognized { readings.removeValue(forKey: primary.id) }
        }
        recognized = false
        recognizing = false
        recognitionFailed = false
    }

    private func validateImage(_ id: UUID, crop: CGRect?, revision expected: UInt64) throws {
        try Task.checkCancellation()
        guard let capture, capture.id == id, revision == expected, includesImage, region == crop, !checkingPrimary
            else { throw CancellationError() }
        guard capture.live else { return }
        guard screenAccess() else {
            discardFrame()
            needsScreenAccess = true
            throw WindowSnapshot.Failure.permission
        }
        guard validImageApproval else {
            discardFrame()
            throw WindowSnapshot.Failure.unavailable
        }
    }

    func reviewedImage() async throws -> WindowSnapshot.ReviewedImage? {
        guard includesImage, let capture else { return nil }
        let crop = region, expected = revision
        try validateImage(capture.id, crop: crop, revision: expected)
        guard let frame else { throw WindowSnapshot.Failure.capture }
        let value = try await frame.reviewedImage(region: crop)
        try validateImage(capture.id, crop: crop, revision: expected)
        return value
    }

    func attachmentPNG() async throws -> Data? {
        guard includesImage, let capture else { return nil }
        let crop = region, expected = revision
        try validateImage(capture.id, crop: crop, revision: expected)
        if let preparedPNG { return preparedPNG }
        guard let frame else { throw WindowSnapshot.Failure.capture }
        let data = try await frame.attachmentPNG(region: crop)
        try validateImage(capture.id, crop: crop, revision: expected)
        return data
    }

    func clear() {
        revision &+= 1
        cancel()
        discardFrame()
        capture = nil
        candidates = nil
        sources = []
        readings = [:]
        excluded = []
        needsAccess = false
        needsScreenAccess = false
    }

    private func discardFrame() {
        revision &+= 1
        frameTask?.cancel()
        frameTask = nil
        frame = nil
        croppedThumbnail = nil
        imagePending = false
        includesImage = false
        region = nil
        discardRecognition()
    }

    private func stop(_ id: CGWindowID) {
        tasks.removeValue(forKey: id)?.cancel()
        reading.remove(id)
        nearbyResults.removeValue(forKey: id)
        finishReadsIfIdle()
    }

    private func cancelNeighbors() {
        nearbyCheck?.cancel()
        nearbyCheck = nil
        for window in sources where !window.primary && reading.contains(window.id) {
            stop(window.id)
            readings[window.id] = .timedOut
        }
        nearbyResults.removeAll()
    }

    private func cancel() {
        cancelNeighbors()
        timeout?.cancel()
        timeout = nil
        for job in tasks.values { job.cancel() }
        tasks.removeAll()
        reading = []
    }

    private func currentWindows(_ snapshot: WindowSnapshot, nearby: Bool? = nil) -> [CaptureWindow] {
        guard let anchor = snapshot.sources.first, anchor.primary else { return [] }
        if let visible { return visible(snapshot) }
        return CaptureWindow.visible(around: anchor, displays: snapshot.displays, nearby: nearby ?? (mode == .nearby))
    }

    func refresh() {
        cancelNeighbors()
        let keepPrimary = primary.flatMap { readings[$0.id] }
        readings = [:]
        sources = []
        needsAccess = false
        guard let capture, let primary else { return }
        if primary.protected || !primary.eligible {
            sources = [primary]
            readings[primary.id] = .protected
            return
        }
        if mode == .image {
            cancel()
            discardRecognition()
            return
        }
        guard trusted() || recognized else { needsAccess = true; return }
        let now = currentWindows(capture)
        guard now.contains(primary) else {
            cancel()
            discardFrame()
            sources = [primary]
            readings[primary.id] = .unavailable
            return
        }
        sources = [primary]
        if mode == .nearby {
            if candidates == nil {
                let available = capture.live ? now : capture.sources
                candidates = Array(available.filter { !$0.primary && !$0.protected && $0.eligible }.prefix(3))
            }
            sources += candidates ?? []
        }
        if !excluded.contains(primary.id) {
            if let keepPrimary, keepPrimary.context != nil || keepPrimary.blocksImage {
                readings[primary.id] = keepPrimary
            } else if !checkingPrimary {
                start(primary, visible: now)
            }
        }
        for window in sources where !window.primary && !excluded.contains(window.id) {
            start(window, visible: now)
        }
    }

    func allow() {
        guard !trusted() else { refresh(); return }
        if requestedAccess, let settings = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(settings)
        } else {
            requestedAccess = true
            request()
        }
        if trusted() { refresh() }
    }

    func toggle(_ window: CaptureWindow) {
        guard sources.contains(window), let capture else { return }
        revision &+= 1
        if excluded.remove(window.id) != nil {
            start(window, visible: currentWindows(capture))
        } else {
            excluded.insert(window.id)
            stop(window.id)
            readings.removeValue(forKey: window.id)
            if window.primary { discardFrame() }
        }
    }

    private func startFrame(_ window: CaptureWindow) {
        imagePending = true
        // A web window may only reveal its private mode through AX. When
        // available, let that check veto this one frame before taking it.
        // Ordinary app text and pixels still start in parallel.
        let privacyCheck = window.confirmedWebWindow ? tasks[window.id] : nil
        frameTask = Task { [weak self, captureFrame] in
            await privacyCheck?.value
            guard !Task.isCancelled else { return }
            let result: WindowSnapshot.Frame?
            do { result = try await captureFrame(window) }
            catch { result = nil }
            guard !Task.isCancelled, let self, let capture = self.capture else { return }
            self.frameTask = nil
            self.imagePending = false
            self.finishReadsIfIdle()
            guard self.screenAccess() else { self.needsScreenAccess = true; return }
            guard !self.excluded.contains(window.id), self.readings[window.id]?.blocksImage != true,
                  self.currentWindows(capture, nearby: false).contains(window) else { return }
            self.frame = result
        }
        limitReads()
    }

    private func start(_ window: CaptureWindow, visible current: [CaptureWindow]) {
        guard trusted() else { needsAccess = true; return }
        guard !window.protected, window.eligible else { readings[window.id] = .protected; return }
        guard current.contains(window) else { readings[window.id] = .unavailable; return }
        reading.insert(window.id)
        tasks[window.id] = Task { [weak self, read] in
            guard !Task.isCancelled else { return }
            let result = await read(window)
            guard !Task.isCancelled, let self, let capture = self.capture else { return }
            self.tasks[window.id] = nil
            guard self.trusted(), result != .permission else {
                self.cancel()
                self.readings = [:]
                self.needsAccess = true
                if capture.live { self.discardFrame() }
                return
            }
            if window.primary {
                self.reading.remove(window.id)
                let valid = self.currentWindows(capture, nearby: false).contains(window)
                self.readings[window.id] = valid ? result : .unavailable
                if !valid || result.blocksImage { self.discardFrame() }
                self.finishReadsIfIdle()
            } else {
                self.nearbyResults[window.id] = result
                self.checkNeighbors()
            }
        }
        limitReads()
    }

    /// Coalesce simultaneous completions into one occlusion check without
    /// holding useful readings for an unresponsive optional app.
    private func checkNeighbors() {
        guard nearbyCheck == nil else { return }
        nearbyCheck = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(16))
            guard !Task.isCancelled, let self, let capture = self.capture else { return }
            self.nearbyCheck = nil
            let now = self.currentWindows(capture)
            for window in self.sources where !window.primary && !self.excluded.contains(window.id) {
                guard let result = self.nearbyResults.removeValue(forKey: window.id) else { continue }
                self.reading.remove(window.id)
                self.readings[window.id] = now.contains(window) && self.trusted() ? result : .unavailable
            }
            self.finishReadsIfIdle()
        }
    }

    private func finishReadsIfIdle() {
        if reading.isEmpty && !imagePending {
            timeout?.cancel()
            timeout = nil
        }
    }

    private func limitReads() {
        guard timeout == nil else { return }
        timeout = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(800))
            guard !Task.isCancelled, let self else { return }
            self.timeout = nil
            for id in self.reading {
                self.stop(id)
                if id == self.primary?.id && self.recognizing {
                    self.recognizing = false
                    self.recognitionFailed = true
                    if self.readings[id] == nil { self.readings[id] = .timedOut }
                } else {
                    self.readings[id] = .timedOut
                }
            }
            if self.imagePending { self.discardFrame() }
        }
    }

    /// Synthetic drawings supply all readings and the already staged PNG.
    package func showExample(_ samples: [(CaptureWindow, MacWindowReading)], mode: Mode, needsAccess: Bool = false) {
        guard capture?.live != true else { return }
        cancel()
        self.mode = mode
        self.needsAccess = needsAccess
        sources = samples.map(\.0)
        readings = Dictionary(uniqueKeysWithValues: samples.map { ($0.0.id, $0.1) })
    }

    isolated deinit { cancel(); discardFrame() }
}

private extension WindowContext {
    func isExcerpt(of original: WindowContext) -> Bool {
        guard application == original.application, title == original.title, primary == original.primary else { return false }
        return outline == original.outline ||
            (partial && outline.hasSuffix("…") && original.outline.hasPrefix(String(outline.dropLast())))
    }
}
#endif
