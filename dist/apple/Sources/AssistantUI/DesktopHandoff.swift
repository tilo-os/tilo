#if os(macOS)
import AppKit
import AssistantCore
import AssistantMacContext
import Observation

/// One invocation of the shortcut, including only the sources the person can
/// inspect here. No image or passage is kept in the conversation or its cache.
@MainActor @Observable
final class DesktopHandoff {
    let id = UUID()
    var prompt = ""
    struct Input: Equatable {
        var request: String
        let windows: [WindowContext]
        let recognized: Bool
        let image: Bool
        let region: CGRect?
        let excluded: Set<CGWindowID>
        let approval: UInt64
    }

    let observed: Date
    let resource: DesktopSnapshotSource?
    let paste: SnapshotObservation?
    private let person: Person?
    private(set) var options: SnapshotOptions?
    private(set) var preparing = false
    private(set) var searching = false
    private(set) var assessing = false
    var verifying = false
    var failure: String?
    var notice: String?
    var checked: String?
    var assignment: SnapshotAssignment?
    var receipt: SnapshotTask?
    var response = ""
    private(set) var answer: SnapshotAssessment?
    private(set) var question: String?
    private(set) var candidates: [SnapshotObservation] = []
    private(set) var included = Set<String>()
    var expanded = false
    var proposedText = ""

    @ObservationIgnored var origin: Input?
    @ObservationIgnored private var sources: [DesktopSnapshotSource] = []
    @ObservationIgnored private var searchTerms: String?
    @ObservationIgnored private var preflight: Task<Void, Never>?
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var timeout: Task<Void, Never>?

    init(person: Person?, at: Date, resource: DesktopSnapshotSource?, pasted: String?) {
        self.person = person
        observed = at
        self.resource = resource
        if let pasted, let clean = WindowOutline.sanitized(pasted) {
            let bounded = Self.bounded(clean.text, bytes: 6_144)
            paste = SnapshotObservation(id: "paste", kind: "pasted", label: "Pasted text",
                                        text: bounded, partial: pasted != bounded)
            expanded = true
        } else {
            paste = nil
            if pasted != nil { notice = "This excerpt couldn’t be shared safely. Choose different text." }
        }
    }

    private static func bounded(_ input: String, bytes: Int) -> String {
        guard input.utf8.count > bytes else { return input }
        var count = 3
        return String(input.prefix { letter in
            count += letter.utf8.count
            return count <= bytes
        }) + "…"
    }

    func belongs(to current: Person?) -> Bool {
        guard let person, let current, let workspace = person.workspaceID, !workspace.isEmpty else { return false }
        return current.id == person.id && current.workspaceID == workspace
    }

    func loadOptions(_ layer: DesktopLayer, recent: Bool = false) {
        preflight?.cancel()
        let warning = options == nil ? notice : nil
        invalidate()
        notice = warning
        options = nil
        failure = nil
        guard belongs(to: layer.model.person), !layer.setupRequired, !layer.offline else {
            failure = SnapshotError.unavailable.errorDescription
            return
        }
        preparing = true
        let source = layer.model.source
        preflight = Task { [weak self, weak layer] in
            do {
                let result = try await source.snapshotOptions()
                guard !Task.isCancelled, let self, let layer, layer.handoff === self,
                      belongs(to: layer.model.person) else { return }
                options = result
                preparing = false
                if recent { findContext(layer, recent: true) }
            } catch {
                guard !Task.isCancelled, let self else { return }
                preparing = false
                failure = (error as? SnapshotError ?? .unavailable).errorDescription
            }
        }
    }

    func input(_ layer: DesktopLayer) -> Input {
        let context = layer.windowContext
        return Input(request: layer.text.trimmingCharacters(in: .whitespacesAndNewlines),
                     windows: context.selected, recognized: context.recognized,
                     image: context.includesImage, region: context.region,
                     excluded: context.excluded, approval: context.revision)
    }

    private func base(_ input: Input) -> [SnapshotObservation] {
        if let resource { return [resource.observation] }
        if let paste { return [paste] }
        return input.windows.enumerated().map { n, window in
            SnapshotObservation(id: input.recognized && window.primary ? "image_text" : "window_\(n)",
                                kind: window.primary ? "window" : "nearby",
                                label: Self.bounded(window.heading, bytes: 384),
                                text: window.outline, partial: window.partial,
                                atMs: Int64(observed.timeIntervalSince1970 * 1_000))
        }
    }

    func query(_ layer: DesktopLayer) -> String {
        let current = input(layer)
        return DesktopSnapshotSources.query(request: current.request, observations: base(current))
    }

    /// Omit a sensitive host observation entirely. Rewriting part of one
    /// would break the provenance that lets the host re-open it.
    static func shareable(_ text: String) -> Bool {
        if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return true }
        guard let clean = WindowOutline.sanitized(text) else { return false }
        return !clean.sensitive && !clean.truncated && !text.unicodeScalars.contains(where: \.properties.isBidiControl)
    }

    private static func shareable(_ item: SnapshotObservation) -> Bool {
        shareable(item.label) && shareable(item.text)
    }

    func selected(_ layer: DesktopLayer) -> [SnapshotObservation] {
        let current = input(layer)
        let relevant = origin == current ? candidates.filter { included.contains($0.id) } : []
        return base(current) + relevant
    }

    func canAssess(_ layer: DesktopLayer) -> Bool {
        guard let options, belongs(to: layer.model.person), !assessing, !searching, !verifying,
              answer == nil, receipt == nil, !layer.offline, !layer.setupRequired else { return false }
        let basis = input(layer)
        guard basis.request.utf8.count <= 4_096, question == nil || !basis.request.isEmpty,
              !basis.image || options.vision else { return false }
        let offered = selected(layer)
        return (basis.image || !offered.isEmpty || !basis.request.isEmpty)
            && offered.count <= 12 && offered.reduce(0) { $0 + $1.text.utf8.count } <= 12_288
    }

    private func valid(_ layer: DesktopLayer, _ approved: Input) -> Bool {
        guard layer.showing, layer.handoff === self, belongs(to: layer.model.person),
              layer.page.hasField, !layer.offline, !layer.model.joinStops, !layer.setupRequired,
              input(layer) == approved, layer.windowContext.validatedSelection() == approved.windows,
              !approved.image || layer.windowContext.validImageApproval else { return false }
        if let resource, resource.current() != resource.observation { return false }
        return sources.allSatisfy { !included.contains($0.observation.id) || $0.current() == $0.observation }
    }

    func inputChanged(_ layer: DesktopLayer) {
        let current = input(layer)
        guard var previous = origin, previous != current else { return }
        previous.request = current.request
        guard previous == current else { invalidate(); return }
        // A clarification must not silently discard the checked context, run
        // a new search, or bring back any unchecked observations.
        let asked = question ?? (answer?.next.kind == "ask" ? answer?.missing : nil)
        cancelWork()
        if let asked, !asked.isEmpty, Self.shareable(asked) { question = asked }
        origin = current
        failure = nil
    }

    func invalidate() {
        cancelWork()
        origin = nil
        searchTerms = nil
        sources.removeAll()
        candidates.removeAll()
        included.removeAll()
        expanded = paste != nil
        if options != nil { failure = nil }
    }

    func cancelWork() {
        work?.cancel()
        timeout?.cancel()
        work = nil
        timeout = nil
        answer = nil
        question = nil
        checked = nil
        assignment = nil
        receipt = nil
        response = ""
        proposedText = ""
        assessing = false
        searching = false
        verifying = false
        notice = nil
    }

    func stopChecking() {
        guard verifying, assignment != nil || receipt != nil else { cancelWork(); return }
        // A write might already have reached the device. Retain the exact
        // submission/receipt for a check instead of inventing a new id.
        work?.cancel()
        work = nil
        verifying = false
        notice = "Stopped checking. A change already sent to Tasks may still finish."
    }

    func stop() {
        preflight?.cancel()
        preflight = nil
        preparing = false
        invalidate()
        options = nil
        prompt = ""
    }

    func toggle(_ item: SnapshotObservation) {
        guard candidates.contains(item) else { return }
        cancelWork()
        if !included.insert(item.id).inserted { included.remove(item.id) }
    }

    /// Offer matching excerpts for review. Looking them up does not consent
    /// to sending them to the model. Each one starts unchecked.
    func findContext(_ layer: DesktopLayer, recent: Bool = false) {
        guard !assessing, let options, !layer.windowContext.pending else { return }
        invalidate()
        let basis = input(layer)
        guard valid(layer, basis) else { fail(.sourcesChanged); return }
        origin = basis
        if recent {
            guard layer.snapshot == nil, layer.target == nil, resource == nil, paste == nil,
                  basis.windows.isEmpty, !basis.image else { fail(.invalidRequest); return }
        } else if let chat = layer.page.chat {
            sources = DesktopSnapshotSources.conversation(model: layer.model, chat: chat,
                                                          request: basis.request, observations: base(basis))
        }
        candidates = sources.map(\.observation)
        expanded = true
        let terms = recent ? "" : query(layer)
        guard recent || !terms.isEmpty else {
            if candidates.isEmpty { notice = "Add a project name or a few distinctive words to narrow the search." }
            return
        }
        searchTerms = recent ? nil : terms
        searching = true
        let source = layer.model.source
        timeout = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(800)) } catch { return }
            guard let self, searching else { return }
            work?.cancel()
            searching = false
            notice = "Related activity took too long. You can continue with the sources here."
        }
        work = Task { [weak self, weak layer] in
            do {
                let validate: SnapshotValidation = { [weak self, weak layer] in
                    guard let self, let layer else { return false }
                    return self.searching && self.valid(layer, basis)
                }
                let found: [SnapshotObservation]
                if recent {
                    let request = SnapshotReview(route: options.route, operation: .recent)
                    guard case .recent(let items) = try await source.inspectSnapshot(request, validating: validate) else {
                        throw SnapshotError.invalidResponse
                    }
                    found = items
                } else {
                    found = try await source.snapshotContext(route: options.route, query: terms, limit: 6, validating: validate)
                }
                guard !Task.isCancelled, let self, let layer else { return }
                guard valid(layer, basis) else { fail(.sourcesChanged); return }
                timeout?.cancel()
                searching = false
                let accepted = found.filter { Self.shareable($0) }
                candidates.append(contentsOf: accepted)
                candidates.sort { ($0.atMs ?? .max) < ($1.atMs ?? .max) }
                if found.count > accepted.count {
                    notice = "Some activity was left out because it may contain private information."
                } else if candidates.isEmpty {
                    notice = recent ? "No recent work available. Add a detail or paste text." : "No related activity found."
                }
            } catch {
                guard !Task.isCancelled else { return }
                self?.fail(error as? SnapshotError ?? .unavailable)
            }
        }
    }

    func assess(_ layer: DesktopLayer) {
        guard canAssess(layer), let options else { return }
        let basis = input(layer)
        if let origin, origin != basis { invalidate() }
        guard valid(layer, basis) else { fail(.sourcesChanged); return }
        guard Self.shareable(basis.request) else {
            failure = "Remove codes or sensitive information from your request before sharing."
            return
        }
        let observations = selected(layer)
        let asked = question
        guard !basis.image || options.vision else { fail(.visionUnavailable); return }
        let source = layer.model.source
        let context = layer.windowContext
        origin = basis
        failure = nil
        notice = nil
        expanded = false
        assessing = true
        work = Task { [weak self, weak layer] in
            do {
                let image = basis.image ? try await context.reviewedImage() : nil
                try Task.checkCancellation()
                guard let self, let layer else { return }
                guard valid(layer, basis), observations == selected(layer), (image != nil) == basis.image else {
                    fail(.sourcesChanged)
                    return
                }
                let request = SnapshotRequest(route: options.route,
                    observedAtMs: Int64(observed.timeIntervalSince1970 * 1_000),
                    request: basis.request, observations: observations, image: image.map(Self.transport), question: asked)
                let result = try await source.assessSnapshot(request, validating: { [weak self, weak layer] in
                    guard let self, let layer else { return false }
                    return self.assessing && self.valid(layer, basis) && self.selected(layer) == observations
                })
                try Task.checkCancellation()
                guard valid(layer, basis), selected(layer) == observations else { fail(.sourcesChanged); return }
                answer = result
                question = nil
                proposedText = result.next.draft
                assessing = false
            } catch {
                guard !Task.isCancelled else { return }
                self?.fail(error as? SnapshotError ?? .unavailable)
            }
        }
    }

    private static func transport(_ value: WindowSnapshot.ReviewedImage) -> SnapshotImage {
        let rect = value.region
        return SnapshotImage(id: "image", jpeg: value.data.base64EncodedString(),
            width: Int(value.pixelSize.width), height: Int(value.pixelSize.height),
            originalWidth: Int(value.originalSize.width), originalHeight: Int(value.originalSize.height),
            x: Int(rect.minX), y: Int(rect.minY), cropWidth: Int(rect.width), cropHeight: Int(rect.height))
    }

    private func fail(_ error: SnapshotError) {
        if error == .sourcesChanged || error == .routeChanged || error == .denied {
            invalidate()
            if error != .sourcesChanged { options = nil }
        } else { cancelWork() }
        failure = error.errorDescription
    }

    struct Check {
        let basis: Input
        let observations: [SnapshotObservation]
        let route: String
        let validate: SnapshotValidation

        var history: [SnapshotObservation] { observations.filter { $0.id.hasPrefix("h_") } }

        @MainActor func requireCurrent() throws {
            try Task.checkCancellation()
            guard validate() else { throw SnapshotError.sourcesChanged }
        }
    }

    /// One cancellable follow-up against the same panel and consent. The
    /// bridge calls validate again immediately before crossing into WebKit.
    func check(_ layer: DesktopLayer, perform: @escaping @MainActor (Check) async throws -> Void) {
        guard let basis = origin, let options, !verifying, !assessing, !searching else { return }
        guard valid(layer, basis) else { fail(.sourcesChanged); return }
        verifying = true
        failure = nil
        notice = nil
        let approved = selected(layer)
        let request = Check(basis: basis, observations: approved, route: options.route) { [weak self, weak layer] in
            guard let self, let layer else { return false }
            return self.verifying && self.valid(layer, basis) && self.options == options && self.selected(layer) == approved
        }
        work = Task { [weak self] in
            do {
                try request.requireCurrent()
                try await perform(request)
                try Task.checkCancellation()
                self?.verifying = false
                self?.work = nil
            } catch {
                guard !Task.isCancelled, let self else { return }
                let problem = error as? SnapshotError ?? .unavailable
                if problem == .unconfirmedTask || problem == .unavailable || problem == .unsupported {
                    verifying = false
                    work = nil
                    failure = problem.errorDescription
                } else { fail(problem) }
            }
        }
    }

    /// No new image is taken. In particular OCR of a frozen crop cannot
    /// establish that an application's current state is unchanged.
    func verifyWindow(_ window: WindowContext, in layer: DesktopLayer) async throws {
        let verified = await layer.windowContext.verify(window)
        try Task.checkCancellation()
        guard verified else {
            layer.cancelCapture(clear: true)
            layer.target = nil
            layer.captureFailure = .unavailable
            throw SnapshotError.sourcesChanged
        }
    }

    func checkSource(_ layer: DesktopLayer) {
        guard let answer, answer.next.kind == "read",
              let item = selected(layer).first(where: { $0.id == answer.next.target }) else { return }
        let source = layer.model.source
        check(layer) { [self] request in
            let basis = request.basis
            if let index = basis.windows.indices.first(where: { "window_\($0)" == item.id }) {
                try await verifyWindow(basis.windows[index], in: layer)
            } else if item.id.hasPrefix("h_") {
                let read = SnapshotReview(route: request.route, operation: .verify, observations: [item])
                do {
                    let result = try await source.inspectSnapshot(read, validating: request.validate)
                    guard result != .unavailable else { throw SnapshotError.unavailable }
                    guard result == .current else { throw SnapshotError.sourcesChanged }
                } catch SnapshotError.unsupported {
                    // Older hosts can repeat only the original approved search.
                    guard let searchTerms else { throw SnapshotError.unsupported }
                    let current = try await source.snapshotContext(route: request.route, query: searchTerms, limit: 6,
                                                                   validating: request.validate)
                    guard current.contains(item) else { throw SnapshotError.sourcesChanged }
                }
            } else if item == resource?.current(), let address = DesktopSnapshotSources.resourceQuery(item) {
                let saved = try await source.snapshotContext(route: request.route, query: address, limit: 6,
                                                              validating: request.validate)
                try request.requireCurrent()
                guard let record = saved.first(where: {
                    $0.reference == address && ["resource", "assignment"].contains($0.kind) && Self.shareable($0)
                }) else {
                    notice = "No saved version was available to compare."
                    return
                }
                if candidates.contains(where: { $0.reference == address && $0 != record && included.contains($0.id) }) {
                    throw SnapshotError.sourcesChanged
                }
                candidates.removeAll { $0.reference == address && $0 != record }
                if !candidates.contains(record) { candidates.insert(record, at: 0) }
                expanded = true
                notice = "Saved version found. Select it to include it in a new review. Unsaved changes may differ."
                return
            } else if !sources.contains(where: { $0.current() == item }) {
                notice = "This is a fixed excerpt. It has no live source to check."
                return
            }
            try request.requireCurrent()
            checked = item.id
            expanded = true
            notice = "Checked again. This source is unchanged."
        }
    }

    func watchable(_ layer: DesktopLayer) -> SnapshotObservation? {
        guard let answer, answer.next.kind == "wait" else { return nil }
        let items = selected(layer).filter {
            $0.id.hasPrefix("h_") && ["assignment", "resource"].contains($0.kind) &&
                $0.reference?.hasPrefix("tl:") == true && answer.evidence.contains($0.id)
        }
        return items.count == 1 ? items.first : nil
    }

    func waitForChange(_ layer: DesktopLayer) {
        guard let item = watchable(layer) else { return }
        check(layer) { [self] request in
            let read = SnapshotReview(route: request.route, operation: .watch, observations: [item])
            let result = try await layer.model.source.inspectSnapshot(read, validating: request.validate)
            try request.requireCurrent()
            switch result {
            case .changed: throw SnapshotError.sourcesChanged
            case .current: notice = "No change confirmed. Checking has stopped."
            default: notice = "This source can’t report changes. No check is running."
            }
        }
        if verifying { notice = "Waiting up to 30 seconds for a change to this source…" }
    }
}
#endif
