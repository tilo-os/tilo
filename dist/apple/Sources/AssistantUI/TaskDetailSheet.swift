import AssistantCore
import SwiftUI

struct TaskDetailSheet: View {
    let id: AssistantTask.ID; var pictured: TaskDetail?
    @Environment(AssistantModel.self) private var model; @Environment(OpenedTask.self) private var opened: OpenedTask?; @Environment(\.dismiss) private var dismiss
    @State private var detail: TaskDetail?; @State private var isReading = true; @State private var comment = ""
    @State private var isSending = false; @State private var isPlacing = false; @State private var reading = 0; @State private var failed: String?
    @FocusState private var writes: Bool

    private var live: AssistantTask? { model.tasks.first { $0.id == id } }
    private var title: String { live?.title ?? detail?.title ?? "" }
    private var state: AssistantTask.State { live?.state ?? detail?.state ?? .upNext }
    private var number: Int? { live?.number ?? detail?.number }
    private var note: String? { let s = (live?.note ?? detail?.note)?.trimmingCharacters(in: .whitespacesAndNewlines); return s?.isEmpty == false ? s : nil }
    private var workingSince: Date? { state == .inProgress ? (live.map(\.workingSince) ?? detail?.workingSince) : nil }
    private var written: String { let b = detail?.body.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""; return b == note ? "" : b }
    private var typed: String { comment.trimmingCharacters(in: .whitespacesAndNewlines) }
    private struct Reads: Equatable { var state: AssistantTask.State; var note: String?; var works: Bool }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 9) {
                    Flow(spacing: 8, lineSpacing: 6) {
                        TaskStatusChip(state: state, since: workingSince)
                        if let number { Text("#\(number)").font(.small12).monospacedDigit().foregroundStyle(Token.ink3) }
                        if live?.isImportant == true { ImportantMark() }
                    }
                    if title.isEmpty { WaitingLines(count: 1) }
                    else { Text(title).font(.tilo(20, .semibold, relativeTo: .title2)).foregroundStyle(Token.ink).fixedSize(horizontal: false, vertical: true).textSelection(.enabled).accessibilityAddTraits(.isHeader) }
                }
                Spacer(minLength: 0); SheetCloseButton(framed: true) { dismiss() }.tip(AssistantWords.close.said)
            }.padding(.horizontal, 20)
            #if os(iOS)
            .padding(.top, phoneSheetGrabber + 4)
            #else
            .padding(.top, 18)
            #endif
            .padding(.bottom, 14)
            Hairline()
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    if let note {
                        let asks = state == .needsInput
                        HStack(alignment: .top, spacing: 10) {
                            Glyph(asks ? .ask : .into).foregroundStyle(asks ? Token.you : Token.ink3)
                            VStack(alignment: .leading, spacing: 2) {
                                if asks { Text(AssistantWords.taskNeedsFromYou.said).font(.tilo(12, .semibold, relativeTo: .caption)).foregroundStyle(Token.you) }
                                Text(note).font(.body14).foregroundStyle(Token.ink).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                            }
                            Spacer(minLength: 0)
                        }.padding(12).background(asks ? Token.youTint : Token.raised, in: RoundedRectangle(cornerRadius: Measure.cardRadius, style: .continuous)).accessibilityElement(children: .combine)
                    }
                    if isReading, detail == nil { WaitingLines() }
                    else if detail == nil {
                        VStack(alignment: .leading, spacing: 10) { Text(model.problem ?? AssistantWords.taskLoadFailed.said).font(.small125).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true); Button(AssistantWords.tryAgain.said) { Task { await read() } }.buttonStyle(BoxButtonStyle()) }
                    } else {
                        if !written.isEmpty { MarkdownText(text: written).font(.body14).foregroundStyle(Token.ink).textSelection(.enabled) }
                        if let all = detail?.comments, !all.isEmpty {
                            VStack(alignment: .leading, spacing: 0) {
                                Text(AssistantWords.taskComments.said).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink2).padding(.bottom, 12).accessibilityAddTraits(.isHeader)
                                ForEach(Array(all.enumerated()), id: \.element.id) { i, one in CommentRow(comment: one, own: isOwn(one) ? model.person : nil, isLast: i == all.count - 1) }
                            }
                        }
                    }
                }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
            }
            Hairline(); foot
        }.background(Token.content)
        #if os(macOS)
        .frame(minWidth: 420, idealWidth: 540, maxWidth: 680, minHeight: 440, idealHeight: 620, maxHeight: 900)
        #else
        .presentationDetents([.large]).presentationDragIndicator(.visible).presentationBackground(Token.content)
        #endif
        .task(id: Reads(state: state, note: note, works: workingSince != nil)) { await read() }
        .interactiveDismissDisabled(isPlacing).accessibilityElement(children: .contain).accessibilityLabel(title)
    }

    private func isOwn(_ c: TaskComment) -> Bool {
        let a = c.author.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(); guard !a.isEmpty, let p = model.person else { return false }
        return a == p.name.lowercased() || a == p.id.value.lowercased() || a == AssistantWords.you.said.lowercased()
    }

    private var foot: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let failed { Text(failed).font(.small125).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true) }
            HStack(alignment: .bottom, spacing: 8) {
                TextField(AssistantWords.taskCommentField.said, text: $comment, axis: .vertical).lineLimit(1...4).textFieldStyle(.plain).font(.body14).focused($writes).onSubmit(send)
                    .padding(.horizontal, 12).padding(.vertical, 8).background(Token.raised, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                Button(action: send) {
                    Glyph(.ret, side: 15, grows: false).foregroundStyle(typed.isEmpty ? Token.ink3 : Token.content).frame(width: 34, height: 34)
                        .background(typed.isEmpty ? Token.raised : Token.ink, in: RoundedRectangle(cornerRadius: 10, style: .continuous)).contentShape(Rectangle())
                }.buttonStyle(.plain).disabled(typed.isEmpty || isSending).keyboardShortcut(.return, modifiers: .command).accessibilityLabel(AssistantWords.send.said).tip(AssistantWords.send.said)
            }
            Flow(spacing: 8, lineSpacing: 8) { presses }.disabled(isPlacing)
        }.padding(.horizontal, 20).padding(.vertical, 14)
    }

    @ViewBuilder private var presses: some View {
        let item = live?.item
        switch state {
        case .resolved:
            Button(AssistantWords.reopen.said) { place("todo", closes: false) }.buttonStyle(BoxButtonStyle())
            Button(AssistantWords.discussInChat.said, action: discuss).buttonStyle(BoxButtonStyle())
        case .needsInput:
            if let item { Button(AssistantWords.showInChat.said) { show(item) }.buttonStyle(BoxButtonStyle(isMain: true)); Button(AssistantWords.discussInChat.said, action: discuss).buttonStyle(BoxButtonStyle()) }
            else { Button(AssistantWords.discussInChat.said, action: discuss).buttonStyle(BoxButtonStyle(isMain: true)) }
            Button(AssistantWords.markDone.said) { place("done", closes: true) }.buttonStyle(BoxButtonStyle()); more
        case .readyForReview, .inProgress, .upNext:
            Button(AssistantWords.markDone.said) { place("done", closes: true) }.buttonStyle(BoxButtonStyle(isMain: state == .readyForReview))
            Button(AssistantWords.discussInChat.said, action: discuss).buttonStyle(BoxButtonStyle())
            if let item { Button(AssistantWords.showInChat.said) { show(item) }.buttonStyle(BoxButtonStyle()) }; more
        }
    }

    private var more: some View {
        Menu {
            if state != .upNext { Button(AssistantWords.moveToUpNext.said) { place("todo", closes: false) } }
            Button(AssistantWords.cancelTask.said, role: .destructive) { place("cancelled", closes: true) }
        } label: { Text(AssistantWords.moreActions.said).font(.button13).foregroundStyle(Token.ink2) }.menuStyle(.borderlessButton).fixedSize()
    }

    private func read() async {
        if let pictured { detail = pictured; isReading = false; return }
        reading += 1; let asked = reading; if detail == nil { isReading = true }
        let found = await model.readTaskDetail(id); guard !Task.isCancelled, asked == reading else { return }
        if let found { detail = found }; isReading = false
    }
    private func place(_ status: String, closes: Bool) {
        guard !isPlacing else { return }; isPlacing = true; failed = nil
        Task {
            let placed = await model.setTaskStatus(id, status: status); isPlacing = false
            guard placed else { failed = model.problem ?? AssistantWords.taskNotChanged.said; return }
            guard closes else { return }
            if let opened, opened.reviewing, let next = model.tasks(.readyForReview).first(where: { $0.id != id }) { opened.review(next.id) } else { dismiss() }
        }
    }
    private func send() {
        let words = typed; guard !words.isEmpty, !isSending else { return }; isSending = true; failed = nil
        Task { if await model.commentOnTask(id, text: words) { comment = ""; await read() } else { failed = model.problem ?? AssistantWords.taskCommentNotSent.said }; isSending = false }
    }
    private func discuss() { leave(); model.begin(AssistantWords.taskDiscussDraft.said(["title": title]) + " ") }
    private func show(_ item: Item.ID) { leave(); model.show(item) }
    private func leave() {
        dismiss()
        #if os(iOS)
        model.showsPanelInMain = false; model.showsPanelElsewhere = false
        #endif
    }
}

struct OpenedTaskSheet: View {
    @Environment(OpenedTask.self) private var opened: OpenedTask?
    var body: some View { if let id = opened?.id ?? opened?.last { TaskDetailSheet(id: id).id(id) } }
}

private struct CommentRow: View {
    let comment: TaskComment; let own: Person?; let isLast: Bool; @Environment(\.wording) private var wording
    private var name: String { if own != nil { return AssistantWords.you.said }; let a = comment.author.trimmingCharacters(in: .whitespacesAndNewlines); return a.isEmpty ? AssistantWords.assistant.said : a }
    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(spacing: 4) {
                if let own { Text(own.initials).font(.tilo(9.5, .semibold, relativeTo: .caption2)).foregroundStyle(Token.onColour).lineLimit(1).minimumScaleFactor(0.5).frame(width: 22, height: 22).background(Token.you, in: Circle()).accessibilityHidden(true) }
                else { Mark(side: 13).frame(width: 22, height: 22).background(Token.asstTint, in: Circle()) }
                if !isLast { Rectangle().fill(Token.line).frame(width: 1.5).frame(maxHeight: .infinity) }
            }.frame(width: 22)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) { Text(name).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink); if let at = comment.at { Text(wording.mark(at)).font(.small12).foregroundStyle(Token.ink3) } }
                MarkdownText(text: comment.body).font(.body14).foregroundStyle(Token.ink).textSelection(.enabled)
            }.frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, isLast ? 0 : 16)
        }.fixedSize(horizontal: false, vertical: true).accessibilityElement(children: .combine)
    }
}
