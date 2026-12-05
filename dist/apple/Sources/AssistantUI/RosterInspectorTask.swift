#if os(macOS)
import AssistantCore
import SwiftUI

struct RosterTaskInspector: View {
    let id: AssistantTask.ID
    let close: () -> Void
    @Environment(AssistantModel.self) private var model
    @Environment(OpenedTask.self) private var opened: OpenedTask?
    @Environment(\.rosterInspectorData) private var data
    @Environment(\.wording) private var wording
    @State private var detail: TaskDetail?
    @State private var loading = true
    @State private var placing = false
    @State private var writing = false
    @State private var comment = ""
    @State private var sending = false
    @State private var titleHovered = false

    private var task: AssistantTask? { model.tasks.first { $0.id == id } }
    private var title: String { task?.title ?? detail?.title ?? "" }
    private var state: AssistantTask.State { task?.state ?? detail?.state ?? .upNext }
    private var info: RosterTaskInfo { data.info(for: id, model: model) }
    private var steps: [RosterStep] { info.steps }
    private var worked: Int { steps.filter { $0.state == .done }.count }
    private var doneEnabled: Bool { !placing && (steps.isEmpty || worked == steps.count || state == .readyForReview) }

    private var related: [Item] {
        model.conversation(.main).items.filter { $0.task?.task == id || $0.id == task?.item }
    }

    private var files: [RosterInspectorFile] {
        if !info.files.isEmpty { return info.files }
        var seen: Set<String> = []
        return related.flatMap { item -> [LiveThing] in
            if case .message(let message) = item.content { return message.live }
            return []
        }.filter { seen.insert($0.mountKey).inserted }.map { .init($0.called, live: $0, isLive: true) }
    }

    private var activity: [RosterActivity] {
        if !info.activity.isEmpty { return info.activity }
        return related.compactMap { item in
            if case .report(let words) = item.content { return .init(RosterChatSummary.clock(item.at, wording), words) }
            return nil
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            RosterInspectorHeader(title: AssistantWords.tasks.said, back: goBack, close: close)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if title.isEmpty && loading { ProgressView().controlSize(.small).padding(6) }
                    if !title.isEmpty {
                        Menu {
                            taskActions
                        } label: {
                            HStack(spacing: 5) {
                                Text(title).font(.roster(size: 15, weight: 600)).tracking(-0.075)
                                if titleHovered { RosterIcon("i-cd", size: 12) }
                            }.frame(minHeight: 20)
                        }
                        .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden)
                        .onHover { titleHovered = $0 }
                        .padding(.horizontal, 6).padding(.top, 4).padding(.bottom, 6)
                        .accessibilityLabel(title).accessibilityHint(AssistantWords.moreActions.said)
                        .help(AssistantWords.moreActions.said)
                        summary
                    }
                    if let note = task?.note ?? detail?.note, !note.isEmpty {
                        Text(note).font(.system(size: 12.5)).foregroundStyle(RosterColor.ink2).padding(6)
                    }
                    RosterInspectorChecklist(steps: steps)
                    if let detail, !detail.body.isEmpty, detail.body != detail.note {
                        MarkdownText(text: detail.body).font(.system(size: 13)).textSelection(.enabled).padding(6)
                    }
                    RosterInspectorFiles(files: files)
                    if !activity.isEmpty {
                        RosterInspectorHeading(name: "Activity")
                        ForEach(activity.indices, id: \.self) { index in
                            let event = activity[index]
                            HStack(alignment: .top, spacing: 8) {
                                Text(event.time).foregroundStyle(RosterColor.ink3).monospacedDigit()
                                    .frame(width: 32, height: 18, alignment: .leading)
                                RosterCardParagraph(text: event.words, fontSize: 12.5, lineHeight: 18, ink: RosterColor.ink2)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }.font(.system(size: 12.5)).padding(.horizontal, 6).padding(.vertical, 2)
                        }
                    }
                    if let comments = detail?.comments, !comments.isEmpty {
                        RosterInspectorHeading(name: AssistantWords.taskComments.said, count: String(comments.count))
                        ForEach(comments) { comment in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack {
                                    Text(comment.author).font(.roster(size: 12, weight: 500))
                                    if let date = comment.at {
                                        Text(wording.mark(date)).foregroundStyle(RosterColor.ink3)
                                    }
                                }.font(.system(size: 12))
                                MarkdownText(text: comment.body).font(.system(size: 13)).textSelection(.enabled)
                            }.padding(6)
                        }
                    }
                    if !loading && detail == nil {
                        Button(AssistantWords.tryAgain.said) { Task { await read() } }
                            .help(AssistantWords.taskLoadFailed.said).padding(6)
                    }
                }.padding(.horizontal, 12).frame(maxWidth: .infinity, alignment: .leading)
            }
            RosterInspectorFooter {
                if state == .resolved {
                    Button(AssistantWords.reopen.said) { place("todo", close: false) }.disabled(placing)
                    Button(AssistantWords.discussInChat.said, action: discuss)
                } else {
                    Button(AssistantWords.stop.said) { place("cancelled") }.disabled(placing)
                    Button(AssistantWords.markDone.said) { place("done") }.disabled(!doneEnabled)
                }
            }
        }
        .contextMenu { taskActions }
        .accessibilityAction(named: AssistantWords.discussInChat.said, discuss)
        .popover(isPresented: $writing) {
            VStack(alignment: .leading, spacing: 10) {
                TextField(AssistantWords.taskCommentField.said, text: $comment, axis: .vertical)
                    .lineLimit(2...8).textFieldStyle(.roundedBorder)
                HStack {
                    Spacer()
                    Button(AssistantWords.cancel.said) { writing = false }
                    Button(AssistantWords.send.said, action: send)
                        .disabled(sending || comment.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }.padding(14).frame(width: 300)
        }
        .task(id: task) { await read() }
    }

    @ViewBuilder private var taskActions: some View {
        Button(AssistantWords.taskCommentField.said) { writing = true }
        Button(AssistantWords.discussInChat.said, action: discuss)
        if let item = task?.item { Button(AssistantWords.showInChat.said) { model.show(item) } }
        if state != .upNext && state != .resolved {
            Button(AssistantWords.moveToUpNext.said) { place("todo", close: false) }
        }
    }

    private var summary: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                HStack(spacing: 5) {
                    RosterTaskStatusGlyph(state: state, progress: steps.isEmpty ? 0 : CGFloat(worked) / CGFloat(steps.count), size: 12)
                    Text(state.named.said).font(.roster(size: 12, weight: 500))
                }
                .padding(.leading, 7).padding(.trailing, 9).frame(height: 22)
                .foregroundStyle(RosterColor.ink2).background(RosterColor.tile, in: Capsule(style: .circular))
                if let number = task?.number ?? detail?.number {
                    Text("#\(number)").monospacedDigit()
                }
                if let started = info.startedByLine {
                    Text(started)
                } else if let since = task?.workingSince ?? detail?.workingSince {
                    Text("Started \(RosterChatSummary.clock(since, wording))")
                }
            }.padding(.top, 2)
            if !info.workers.isEmpty {
                Flow(spacing: 6, lineSpacing: 3) {
                    Text("Worked on by").frame(height: 22)
                    ForEach(info.workers, id: \.self) { chat in
                        let agent: SubAgent? = if case .subAgent(let id) = chat { model.subAgent(id) } else { nil }
                        let summary = RosterChatSummary(agent: agent, conversation: model.conversation(chat), wording: wording)
                        Button {
                            opened?.isShown = false
                            model.open(chat)
                            model.showsPanel = true
                        } label: {
                            HStack(spacing: 5) {
                                RosterTile(chat == .main ? .main : summary.presence, size: .x)
                                Text(agent?.role.isEmpty == false ? agent!.role : summary.name)
                                    .font(.roster(size: 12, weight: 500)).foregroundStyle(RosterColor.ink)
                            }
                            .padding(.leading, 3).padding(.trailing, 8).frame(height: 22)
                            .overlay { Capsule(style: .circular).strokeBorder(RosterColor.hairline, lineWidth: 1) }
                        }.buttonStyle(.plain)
                    }
                }.padding(.top, 8)
            }
        }
        .font(.system(size: 12.5)).foregroundStyle(RosterColor.ink3).padding(.horizontal, 6)
    }

    private func goBack() {
        opened?.isShown = false
        model.showTasks(model.panelTab)
    }

    private func discuss() {
        goBack()
        model.begin(AssistantWords.taskDiscussDraft.said(["title": title]) + " ")
    }

    private func read() async {
        loading = detail == nil
        let result = await model.readTaskDetail(id)
        guard !Task.isCancelled else { return }
        if let result { detail = result }
        loading = false
    }

    private func place(_ status: String, close: Bool = true) {
        guard !placing else { return }
        placing = true
        Task {
            defer { placing = false }
            guard await model.setTaskStatus(id, status: status), close, opened?.id == id else { return }
            if opened?.reviewing == true, let next = model.tasks(.readyForReview).first(where: { $0.id != id }) {
                opened?.review(next.id)
            } else { goBack() }
        }
    }

    private func send() {
        let text = comment.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !sending, !text.isEmpty else { return }
        sending = true
        Task {
            defer { sending = false }
            guard await model.commentOnTask(id, text: text) else { return }
            comment = ""
            writing = false
            await read()
        }
    }
}

extension View {
    /// The reference sets line boxes independently of the native font's default leading.
    func rosterLineHeight(_ height: CGFloat, size: CGFloat) -> some View {
        let extra = max(0, height - ceil(NSFont.systemFont(ofSize: size).ascender - NSFont.systemFont(ofSize: size).descender))
        return lineSpacing(extra).padding(.vertical, extra / 2).frame(minHeight: height)
    }
}
#endif
