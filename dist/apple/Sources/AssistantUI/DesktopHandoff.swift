#if os(macOS)
import AppKit
import AssistantCore
import Observation

/// One invocation of the shortcut, including only the sources the person can
/// inspect here. No image or passage is kept in the conversation or its cache.
@MainActor @Observable
final class DesktopHandoff {
    let id = UUID()
    var prompt = ""
    struct Input: Equatable {
        let request: String
        let windows: [WindowContext]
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
    private(set) var verifying = false
    private(set) var failure: String?
    private(set) var notice: String?
    private(set) var answer: SnapshotAssessment?
    private(set) var candidates: [SnapshotObservation] = []
    private(set) var included = Set<String>()
    var expanded = false
    var proposedText = ""

    @ObservationIgnored private var origin: Input?
    @ObservationIgnored private var sources: [DesktopSnapshotSource] = []
    @ObservationIgnored private var searchTerms: String?
    @ObservationIgnored private var preflight: Task<Void, Never>?
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var timeout: Task<Void, Never>?

    init(person: Person?, at: Date, resource: DesktopSnapshotSource?, pasted: String?) {
        self.person = person
        observed = at
        self.resource = resource
        if let pasted {
            let bounded = Self.bounded(pasted, bytes: 6_144)
            paste = SnapshotObservation(id: "paste", kind: "pasted", label: "Pasted text",
                                        text: bounded, partial: pasted != bounded)
            expanded = true
        } else {
            paste = nil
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

    func start(_ layer: DesktopLayer) {
        loadOptions(layer)
    }

    func loadOptions(_ layer: DesktopLayer) {
        preflight?.cancel()
        invalidate()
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
                     windows: context.selected, image: context.includesImage, region: context.region,
                     excluded: context.excluded, approval: context.revision)
    }

    private func base(_ input: Input) -> [SnapshotObservation] {
        if let resource { return [resource.observation] }
        if let paste { return [paste] }
        return input.windows.enumerated().map { n, window in
            SnapshotObservation(id: "window_\(n)", kind: window.primary ? "window" : "nearby",
                                label: Self.bounded(window.heading, bytes: 384),
                                text: window.outline, partial: window.partial,
                                atMs: Int64(observed.timeIntervalSince1970 * 1_000))
        }
    }

    func query(_ layer: DesktopLayer) -> String {
        let current = input(layer)
        return DesktopSnapshotSources.query(request: current.request, observations: base(current))
    }

    func selected(_ layer: DesktopLayer) -> [SnapshotObservation] {
        let current = input(layer)
        let relevant = origin == current ? candidates.filter { included.contains($0.id) } : []
        return base(current) + relevant
    }

    func canAssess(_ layer: DesktopLayer) -> Bool {
        guard let options, belongs(to: layer.model.person), !assessing, !searching, !verifying,
              answer == nil, !layer.offline, !layer.setupRequired else { return false }
        let basis = input(layer)
        guard basis.request.utf8.count <= 4_096, !basis.image || options.vision else { return false }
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
        if let origin, origin != input(layer) { invalidate() }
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
        proposedText = ""
        assessing = false
        searching = false
        verifying = false
        notice = nil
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
    func findContext(_ layer: DesktopLayer) {
        guard !assessing, let options, !layer.windowContext.pending else { return }
        invalidate()
        let basis = input(layer)
        guard valid(layer, basis) else { fail(.sourcesChanged); return }
        origin = basis
        if let chat = layer.page.chat {
            sources = DesktopSnapshotSources.conversation(model: layer.model, chat: chat,
                                                          request: basis.request, observations: base(basis))
        }
        candidates = sources.map(\.observation)
        expanded = true
        let terms = query(layer)
        guard !terms.isEmpty else {
            if candidates.isEmpty { notice = "Add a project name or a few distinctive words to narrow the search." }
            return
        }
        searchTerms = terms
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
                let found = try await source.snapshotContext(route: options.route, query: terms, limit: 6,
                    validating: { [weak self, weak layer] in
                        guard let self, let layer else { return false }
                        return self.searching && self.valid(layer, basis)
                    })
                guard !Task.isCancelled, let self, let layer else { return }
                guard valid(layer, basis) else { fail(.sourcesChanged); return }
                timeout?.cancel()
                searching = false
                candidates.append(contentsOf: found)
                if candidates.isEmpty { notice = "No related activity found." }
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
        let observations = selected(layer)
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
                    request: basis.request, observations: observations, image: image.map(Self.transport))
                let result = try await source.assessSnapshot(request, validating: { [weak self, weak layer] in
                    guard let self, let layer else { return false }
                    return self.assessing && self.valid(layer, basis) && self.selected(layer) == observations
                })
                try Task.checkCancellation()
                guard valid(layer, basis), selected(layer) == observations else { fail(.sourcesChanged); return }
                answer = result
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

    /// A proposed read may refer only to an already reviewed observation.
    /// Its original source is re-read independently, without an agent tool
    /// call, a new screen capture, or a model-supplied resource address.
    func checkSource(_ layer: DesktopLayer) {
        guard let answer, answer.next.kind == "read", let options,
              let item = selected(layer).first(where: { $0.id == answer.next.target }),
              let basis = origin, !verifying else { return }
        guard valid(layer, basis) else { fail(.sourcesChanged); return }
        verifying = true
        notice = nil
        let source = layer.model.source
        work = Task { [weak self, weak layer] in
            guard let self, let layer else { return }
            do {
                let verified: Bool
                if let index = basis.windows.indices.first(where: { "window_\($0)" == item.id }) {
                    verified = await layer.windowContext.verify(basis.windows[index])
                } else if item.id.hasPrefix("h_"), let searchTerms {
                    let current = try await source.snapshotContext(route: options.route, query: searchTerms, limit: 6,
                        validating: { [weak self, weak layer] in
                            guard let self, let layer else { return false }
                            return self.verifying && self.valid(layer, basis) && self.selected(layer).contains(item)
                        })
                    verified = current.contains(item)
                } else if let original = ([resource].compactMap { $0 } + sources).first(where: { $0.observation.id == item.id }) {
                    verified = original.current() == item
                } else {
                    verified = paste == item
                }
                try Task.checkCancellation()
                guard verified, valid(layer, basis) else {
                    if item.kind == "window" || item.kind == "nearby" || item == resource?.observation {
                        // A title and geometry match cannot undo an observed change
                        // in content. Invalidate the frame as well as its text.
                        layer.cancelCapture(clear: true)
                        layer.target = nil
                        layer.captureFailure = .unavailable
                    }
                    fail(.sourcesChanged)
                    return
                }
                verifying = false
                expanded = true
                if item.kind == "pasted" { notice = "This is the text you pasted." }
                else if item.kind == "window" && layer.windowContext.recognized {
                    notice = "The text matches the captured image. The live window wasn’t read again."
                } else { notice = "Checked again. This source is unchanged." }
            } catch {
                guard !Task.isCancelled else { return }
                self.fail(error as? SnapshotError ?? .unavailable)
            }
        }
    }
}
#endif
