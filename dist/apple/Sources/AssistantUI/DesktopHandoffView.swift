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
            if layer.snapshot == nil { localSource }
            if let answer = review.answer { result(answer) }
            disclosure
            if review.expanded { evidence }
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
            if review.answer == nil { destination }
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
                layer.cancelCapture(clear: true)
                layer.focusRequest += 1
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
                    DesktopButton("Find related activity", .secondary) { review.findContext(layer) }
                        .help("Look for matches in this conversation and permitted workspace sources. You choose which matches to include.")
                        .accessibilityHint(Text("Search terms · \(review.query(layer))"))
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
            } else if !layer.windowContext.canShare && review.paste == nil && review.resource == nil && !layer.windowContext.pending {
                detail("No window text selected. Review the window, add a detail, or paste text.")
                DesktopButton("Paste text", .secondary, action: layer.usePastedContext)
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
                    DesktopLine()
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
                DesktopButton("Check source again", .secondary) { review.checkSource(layer) }
                    .disabled(review.verifying)
            }
            if !answer.next.draft.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("Draft for review").desktopType(14, .semibold)
                        Spacer()
                        DesktopButton("Copy draft", .secondary) {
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
                                .accessibilityLabel("Proposed draft")
                        }
                        .padding(9)
                        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 9))
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .desktopStretch()
    }
}
#endif
