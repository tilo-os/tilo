#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

/// The window tile owns the pixels. Everything else the person can share is
/// listed here, beside the destination, before they press Return.
struct DesktopHandoffView: View {
    let layer: DesktopLayer
    @Bindable var review: DesktopHandoff
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let receipt = review.receipt {
                taskStatus(receipt)
            } else if let task = review.assignment {
                confirm(task)
            } else {
                if review.resource != nil || review.paste != nil { localSource }
                if let answer = review.answer { result(answer) }
                if let question = review.question {
                    HStack(alignment: .top, spacing: 8) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("Replying to").desktopType(13, .semibold)
                            detail(question)
                        }
                        DesktopTool(label: "Remove question", icon: "x", side: 28, size: 14, action: review.cancelWork)
                    }
                }
                disclosure
                if review.expanded { evidence }
                existingTasks
            }
            if let failure = review.failure {
                HStack {
                    detail(failure)
                    if review.options == nil {
                        DesktopButton("Try again", .secondary) { review.loadOptions(layer) }
                    }
                }
            } else if let notice = review.notice {
                detail(notice)
            }
            if review.answer == nil && review.receipt == nil { destination }
        }
        .padding(.horizontal, 20).padding(.top, 14)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.15), value: review.expanded)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.16), value: review.answer != nil)
    }

    private var localSource: some View {
        HStack(spacing: 10) {
            DesktopIcon(review.paste == nil ? "doc.text" : "doc.on.clipboard", 19)
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: review.resource?.observation.label ?? "Pasted text").desktopType(14, .semibold)
                Text(verbatim: review.resource?.observation.text ?? review.paste?.text ?? "")
                    .desktopType(13, color: DesktopStyle.dim).lineLimit(2)
            }.desktopStretch()
            DesktopTool(label: "Remove source", icon: "x", side: 28, size: 14) {
                layer.withoutWindow(recent: false)
            }
        }
    }

    private var disclosure: some View {
        let selected = review.selected(layer)
        let count = selected.count + (layer.windowContext.includesImage ? 1 : 0)
        return HStack(spacing: 8) {
            Button {
                review.expanded.toggle()
            } label: {
                HStack(spacing: 5) {
                    DesktopIcon(review.expanded ? "chevron.down" : "chevron.right", 11)
                    Text(count == 0 ? "Choose sources" : count == 1 ? "1 source" : "\(count) sources")
                        .desktopType(13, .medium)
                }.frame(minHeight: 28)
            }.buttonStyle(DesktopPress())
            if review.searching {
                ProgressView().controlSize(.small)
                DesktopButton("Cancel", action: review.cancelWork)
            } else if review.answer == nil && !review.assessing {
                if !review.candidates.isEmpty {
                    DesktopButton("Clear related activity", action: review.invalidate)
                } else if review.options != nil, !layer.windowContext.pending {
                    if !review.query(layer).isEmpty {
                        DesktopButton("Find related activity", .secondary) { review.findContext(layer) }
                            .help("Search this conversation and permitted workspace sources for “\(review.query(layer))”. Choose what to include.")
                            .accessibilityHint(Text("Search terms · \(review.query(layer))"))
                    }
                    DesktopButton("Recent work") { layer.withoutWindow(recent: true) }
                        .help("Discard this capture and show your recent workspace actions and open assignments instead.")
                }
            }
            Spacer(minLength: 0)
            if layer.snapshot != nil && !review.assessing && review.answer == nil {
                DesktopButton("Ask in chat", action: layer.useChatInstead)
                    .help("Switch to a chat draft. Related activity stays out of the draft.")
            }
        }
    }

    @ViewBuilder private var destination: some View {
        if review.preparing {
            detail("Checking where your assistant runs…")
        } else if let options = review.options {
            if layer.windowContext.includesImage && !options.vision {
                detail("This model can’t view images. Remove the image in Review or use text instead.")
            } else if layer.text.utf8.count > 4_096 {
                detail("Shorten your request before continuing.")
            } else if review.selected(layer).count > 12 || review.selected(layer).reduce(0, { $0 + $1.text.utf8.count }) > 12_288 {
                detail("There’s too much to share at once. Uncheck a source to continue.")
            } else if !layer.windowContext.canShare && review.paste == nil && review.resource == nil &&
                        review.included.isEmpty && !layer.windowContext.pending {
                if review.candidates.isEmpty {
                    detail("Choose recent work, paste text or add a detail to continue.")
                    DesktopButton("Paste text", .secondary, action: layer.usePastedContext)
                }
            }
            if !layer.draft.files.isEmpty || layer.draft.answers != nil || layer.draft.liveTopic != nil || !layer.draft.windowContext.isEmpty {
                detail("Other chat attachments and replies stay in your draft.")
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    DesktopIcon("lock", 12)
                    Text(verbatim: options.model + " · " + options.destination)
                        .desktopType(12, .medium, color: DesktopStyle.dim).textSelection(.enabled)
                }
                detail("Return shares your words and selected sources for this review. Nothing is posted or changed.")
            }
        }
    }

    private var evidence: some View {
        let items = review.selected(layer)
        return ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let image = layer.snapshot, layer.windowContext.includesImage {
                    Button { layer.inspecting = true } label: {
                        Label(layer.windowContext.region == nil ? "Review window image" : "Review cropped image",
                              systemImage: "photo").desktopType(13, .medium)
                    }.buttonStyle(DesktopPress()).help(image.application)
                }
                ForEach(items.filter { current in !review.candidates.contains(where: { $0.id == current.id }) }) { item in
                    passage(item, selectable: false)
                }
                if !review.candidates.isEmpty {
                    DesktopLine(inset: 0)
                    detail("Select the activity you want your assistant to see.")
                    ForEach(review.candidates) { item in passage(item, selectable: true) }
                } else if !review.query(layer).isEmpty && review.answer == nil {
                    detail("Search terms · " + review.query(layer))
                }
            }
            .desktopStretch().padding(12)
        }
        .frame(height: 180)
        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 10))
    }

    private func passage(_ item: SnapshotObservation, selectable: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                if selectable {
                    Toggle(isOn: Binding(get: { review.included.contains(item.id) },
                                         set: { _ in review.toggle(item) })) {
                        Text(verbatim: item.label).desktopType(13, .semibold)
                    }.toggleStyle(.checkbox)
                } else {
                    Text(verbatim: item.label).desktopType(13, .semibold)
                }
                Spacer(minLength: 6)
                if item.partial { Text("Excerpt").desktopType(12, color: DesktopStyle.dim) }
                if let date = item.atMs {
                    Text(Date(timeIntervalSince1970: Double(date) / 1000), format: .dateTime.month().day().hour().minute())
                        .desktopType(12, color: DesktopStyle.dim)
                }
            }
            Text(verbatim: item.text).desktopType(13, color: RosterColor.ink2)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            if let reference = item.reference, !reference.isEmpty {
                Text(verbatim: reference).font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(DesktopStyle.dim).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .desktopStretch()
    }

    private func detail(_ text: String) -> some View {
        Text(verbatim: text).desktopType(13, color: DesktopStyle.dim)
            .fixedSize(horizontal: false, vertical: true).desktopStretch()
    }

    private func citations(_ ids: [String]) -> some View {
        let inputs = review.selected(layer)
        let titles = ids.compactMap { id in
            id == "image" ? "Window image" : inputs.first(where: { $0.id == id })?.label
        }
        return Group {
            if !titles.isEmpty {
                Button { review.expanded = true } label: {
                    Text(verbatim: titles.joined(separator: " · ")).desktopType(12, color: DesktopStyle.dim)
                        .multilineTextAlignment(.leading)
                }.buttonStyle(DesktopPress()).accessibilityHint("Review the supporting sources.")
            }
        }
    }

    private func result(_ answer: SnapshotAssessment) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("What’s happening").desktopType(15, .semibold)
            Text(verbatim: answer.state).desktopType(15).textSelection(.enabled)
            citations(answer.evidence)
            if !answer.goals.isEmpty {
                Text(answer.goals.count > 1 ? "Possible goals" : "Likely goal").desktopType(14, .semibold)
                ForEach(Array(answer.goals.enumerated()), id: \.offset) { _, goal in
                    VStack(alignment: .leading, spacing: 4) {
                        if answer.goals.count > 1 {
                            Button {
                                layer.text = goal.goal
                                layer.focusRequest += 1
                            } label: {
                                Label(goal.goal, systemImage: "arrow.up.left").desktopType(14, .medium)
                                    .multilineTextAlignment(.leading)
                            }.buttonStyle(DesktopPress()).help("Use this as my goal")
                        } else {
                            Text(verbatim: goal.goal).desktopType(14)
                        }
                        if !goal.gap.isEmpty { detail(goal.gap) }
                        if goal.evidence != answer.evidence { citations(goal.evidence) }
                    }
                }
            }
            DesktopLine()
            Text(verbatim: answer.next.summary).desktopType(15, .medium).textSelection(.enabled)
            if !answer.missing.isEmpty, answer.missing != answer.next.summary {
                detail(answer.missing)
            }
            if !answer.next.check.isEmpty { detail(answer.next.check) }
            if answer.next.kind == "read" {
                DesktopButton(answer.next.target == review.resource?.observation.id ? "Look up saved version" : "Check source again",
                              .secondary) { review.checkSource(layer) }
                    .disabled(review.verifying)
            }
            if let item = review.watchable(layer) {
                DesktopButton("Wait for a change · 30s", .secondary) { review.waitForChange(layer) }
                    .disabled(review.verifying).help(item.label)
            }
            if !answer.next.draft.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("Prepared for you").desktopType(14, .semibold)
                        Spacer()
                        DesktopButton("Copy result", .secondary) {
                            let board = layer.model.pasteboard
                            board.clearContents()
                            board.setString(review.proposedText, forType: .string)
                        }.disabled(review.proposedText.isEmpty)
                    }
                    // Fit a short answer without reserving a long editor's
                    // height. Longer drafts scroll inside the same surface.
                    Text(verbatim: review.proposedText + " ")
                        .font(.system(size: 15)).lineLimit(2...7)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(6).hidden().accessibilityHidden(true)
                        .overlay {
                            TextEditor(text: $review.proposedText)
                                .font(.system(size: 15)).scrollContentBackground(.hidden)
                                .accessibilityLabel("Prepared result")
                        }
                        .padding(9)
                        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 9))
                }
            }
            if review.canOfferTask(layer) {
                DesktopButton("Review task…", .secondary) { review.reviewTask(layer) }
                    .help("Check whether your assistant can take this on. Review the exact text before saving it in Tasks.")
                    .disabled(review.verifying)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .desktopStretch()
    }

    @ViewBuilder private var existingTasks: some View {
        ForEach(review.taskIDs(layer), id: \.self) { id in
            let item = review.selected(layer).first { $0.reference == "tl:so.tilo.tasks:" + id }
            VStack(alignment: .leading, spacing: 4) {
                detail(item?.label ?? "Task")
                HStack {
                    DesktopButton("Open in Tasks", .secondary) { review.openTask(id, in: layer) }
                    DesktopButton("Check status") { review.checkTask(id, in: layer) }
                        .help("Read the current status of an assignment you made.")
                }
            }.disabled(review.verifying || review.assessing)
        }
    }

    private func confirm(_ task: SnapshotAssignment) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            Text("Assign to your assistant").desktopType(15, .semibold)
            detail("Tasks will save the text below for workspace members who have access. Your assistant gets \(SnapshotAssignment.seconds) seconds and no tools. No image or other source is attached.")
            if layer.windowContext.includesImage || layer.windowContext.recognized {
                detail("The image reflects the moment you captured it. Check the text against your work before assigning.")
            }
            detail("Assistant · " + task.agent)
            // DesktopRoot scrolls long reviews. Keep the confirmation below
            // the entire brief, including its final verification step.
            VStack(alignment: .leading, spacing: 8) {
                Text(verbatim: task.goal).desktopType(15, .semibold)
                Text(verbatim: task.brief).desktopType(14)
            }.fixedSize(horizontal: false, vertical: true).textSelection(.enabled).desktopStretch().padding(12)
                .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 10))
            HStack {
                Spacer()
                DesktopButton("Back") { review.assignment = nil; review.failure = nil }
                DesktopButton("Assign in Tasks", .primary) { review.confirmTask(layer) }
            }.disabled(review.verifying)
        }
    }

    private func taskStatus(_ task: SnapshotTask) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            Text(verbatim: task.status).desktopType(15, .semibold)
            if let detail = task.detail {
                Text(verbatim: detail).desktopType(14).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let reply = task.reply {
                TextField(reply == .answer ? "Answer in Tasks" : "What should change?", text: $review.response, axis: .vertical)
                    .textFieldStyle(.plain).lineLimit(1...5).desktopType(14).padding(10)
                    .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 9))
                detail("Your reply will be saved on this task and can resume the same assistant.")
            }
            HStack {
                DesktopButton("Open in Tasks", .secondary) { review.openTask(task.id, in: layer) }
                DesktopButton("Refresh") { review.checkTask(task.id, in: layer) }
                Spacer()
                if let reply = task.reply {
                    DesktopButton(reply == .answer ? "Answer in Tasks" : "Request revision", .primary) { review.replyToTask(layer) }
                        .disabled(!(1...4_096).contains(review.response.trimmingCharacters(in: .whitespacesAndNewlines).utf8.count))
                }
            }
        }.disabled(review.verifying)
    }
}
#endif
