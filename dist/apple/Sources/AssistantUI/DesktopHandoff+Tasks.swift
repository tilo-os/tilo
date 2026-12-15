#if os(macOS)
import AssistantCore
import Foundation

extension DesktopHandoff {
    /// Only a reviewed workspace reference (or a real Tasks receipt) can
    /// identify existing work. Similar-looking titles never merge tasks.
    func taskIDs(_ layer: DesktopLayer) -> [String] {
        let prefix = "tl:so.tilo.tasks:"
        return selected(layer).compactMap { item in
            guard item.id.hasPrefix("h_"), item.kind == "assignment",
                  let ref = item.reference, ref.hasPrefix(prefix) else { return nil }
            let id = String(ref.dropFirst(prefix.count))
            return Self.taskReference(id) == nil ? nil : id
        }
    }

    private static func taskReference(_ id: String) -> String? {
        let ref = "record:so.tilo.tasks:" + id
        guard id.wholeMatch(of: /root-[A-Za-z0-9_-]+\/[A-Za-z0-9_-]+/) != nil,
              OpenLink.accepts(reference: ref) else { return nil }
        return ref
    }

    func openTask(_ id: String, in layer: DesktopLayer) {
        guard layer.handoff === self, belongs(to: layer.model.person),
              receipt?.id == id || taskIDs(layer).contains(id), let ref = Self.taskReference(id) else { return }
        layer.openInWindow(LiveThing(id: .init(ref), title: "Task", chat: layer.chat, reference: ref, appName: "Tasks"))
    }

    func canOfferTask(_ layer: DesktopLayer) -> Bool {
        guard let answer, answer.goals.count == 1, answer.missing.isEmpty,
              receipt == nil, assignment == nil, taskIDs(layer).isEmpty,
              !selected(layer).contains(where: { $0.reference?.hasPrefix("record:so.tilo.tasks:") == true }) else { return false }
        switch answer.next.kind {
        case "prepare": return !proposedText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case "read": return checked == answer.next.target
        default: return false
        }
    }

    /// Build a separate, inspectable text-only instruction. A proposed
    /// result is editable before this point. No images, excerpts, source
    /// links, permissions or conversation history are attached.
    func reviewTask(_ layer: DesktopLayer) {
        guard canOfferTask(layer), let answer, let goal = answer.goals.first else { return }
        let text = [answer.state, goal.gap, answer.next.summary, proposedText, answer.next.check]
            .filter { !$0.isEmpty }.joined(separator: "\n\n")
        guard text.utf8.count <= 12_288 else {
            failure = "Shorten the proposed work before assigning it."
            return
        }
        guard Self.shareable(goal.goal), Self.shareable(text) else {
            failure = "The proposed task may contain sensitive information. Review the text before saving."
            return
        }
        let proposal = proposedText
        check(layer) { [self] request in
            let review = SnapshotReview(route: request.route, operation: .assignment, observations: request.history)
            let result = try await layer.model.source.inspectSnapshot(review, validating: request.validate)
            try request.requireCurrent()
            guard proposedText == proposal else { return }
            if result == .changed { throw SnapshotError.sourcesChanged }
            guard case .assignment(let agent) = result else {
                notice = "This workspace doesn’t offer an independent task to your assistant."
                return
            }
            assignment = SnapshotAssignment(agent: agent, goal: goal.goal, brief: text)
            expanded = false
        }
    }

    func confirmTask(_ layer: DesktopLayer) {
        guard let assignment else { return }
        check(layer) { [self] request in
            for window in request.basis.windows where !(window.primary && request.basis.recognized) {
                try await verifyWindow(window, in: layer)
            }
            try request.requireCurrent()
            let current: SnapshotValidation = { [weak self] in
                request.validate() && self?.assignment == assignment
            }
            let task = try await layer.model.source.snapshotTask(.submit(assignment, history: request.history),
                                                                 route: request.route, validating: current)
            try request.requireCurrent()
            guard current(), Self.taskReference(task.id) != nil else { throw SnapshotError.unconfirmedTask }
            self.assignment = nil
            receipt = task
            response = ""
        }
    }

    func checkTask(_ id: String, in layer: DesktopLayer) {
        guard receipt?.id == id || taskIDs(layer).contains(id) else { return }
        check(layer) { [self] request in
            let task = try await layer.model.source.snapshotTask(.status(id: id), route: request.route,
                                                                 validating: request.validate)
            try request.requireCurrent()
            guard task.id == id else { throw SnapshotError.invalidResponse }
            if receipt != task { response = "" }
            receipt = task
            expanded = false
        }
    }

    func replyToTask(_ layer: DesktopLayer) {
        let words = response.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let receipt, receipt.reply != nil, (1...4_096).contains(words.utf8.count) else { return }
        guard Self.shareable(words) else {
            failure = "Remove codes or sensitive information from your reply."
            return
        }
        check(layer) { [self] request in
            let current: SnapshotValidation = { [weak self] in
                request.validate() && self?.receipt == receipt &&
                    self?.response.trimmingCharacters(in: .whitespacesAndNewlines) == words
            }
            let result = try await layer.model.source.snapshotTask(.reply(receipt, text: words),
                                                                    route: request.route, validating: current)
            try request.requireCurrent()
            guard current(), receipt.id == result.id, result.binding != receipt.binding else {
                throw SnapshotError.unconfirmedTask
            }
            self.receipt = result
            response = ""
        }
    }
}
#endif
