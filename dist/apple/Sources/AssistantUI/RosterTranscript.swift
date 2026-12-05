#if os(macOS)
import AssistantCore
import SwiftUI

extension EnvironmentValues {
    /// Pins the same hover a pointer would produce when capturing a still.
    @Entry public var rosterHoveredPiece: Item.ID?
    @Entry public var rosterHoveredAgent: SubAgent.ID?
    @Entry var rosterBubbleTone: BubbleTone = .plain
    @Entry var rosterTranscriptWidth: CGFloat = 0
    @Entry var rosterJob = false
}

extension Conversation.Row {
    var isQuickQuestion: Bool {
        if case .piece(let item, _) = self, case .question(let question) = item.content { question.text.isEmpty } else { false }
    }

    /// The stacked CSS margins between timeline elements. SwiftUI's stack owns the inter-row space.
    func rosterGap(after previous: Self?) -> CGFloat {
        guard let previous else { return 0 }
        switch self {
        case .mark: return 11
        case .caption: return 12
        case .task:
            if case .mark = previous { return 7 }
            return 8
        case .piece(let item, _):
            if item.activity != nil { return 5 }
            switch item.content {
            case .question(let q): return q.text.isEmpty ? 6 : 8
            case .secret, .connection: return 8
            case .message(let m):
                if m.text.isEmpty, !m.live.isEmpty {
                    if case .task = previous { return 8 }
                    return 5
                }
                if case .caption = previous { return 4 }
                if m.author == .person {
                    if case .mark = previous { return 7 }
                    return 6
                }
            default: break
            }
            if case .task = previous { return 5 }
            if case .piece(let p, _) = previous {
                switch p.content {
                case .message(let prior):
                    switch prior.author {
                    case .mainAgent: return 8
                    case .person: return 6
                    case .assistant: break
                    }
                case .question, .secret, .connection, .event: return 8
                default: break
                }
            }
            return 3
        }
    }
}

struct RosterJobLandmark: ViewModifier {
    @Environment(\.rosterJob) private var isJob
    func body(content: Content) -> some View {
        if isJob { content.rosterLandmark("transcript.job") } else { content }
    }
}

/// Preserve inline Markdown. Workspace links to tasks appear as the named task inside the sentence.
struct RosterParagraph: View {
    let words: String
    @Environment(AssistantModel.self) private var model: AssistantModel?
    @Environment(OpenedTask.self) private var opened: OpenedTask?

    var body: some View {
        if let text = InlineReadings.reading(of: words) {
            if text.runs.contains(where: { task(for: $0.link) != nil }) {
                Flow(spacing: 0, lineSpacing: 0) {
                    ForEach(Array(text.runs.enumerated()), id: \.offset) { _, run in
                        if let task = task(for: run.link) {
                            Button { model?.showTasks(); opened?.open(task.id) } label: {
                                HStack(spacing: 4) {
                                    RosterIcon("i-eye", size: 12).foregroundStyle(RosterColor.accent)
                                    Text(task.title).font(.roster(size: 13.5, weight: 500))
                                }
                                .padding(.leading, 4).padding(.trailing, 6).frame(minHeight: 18)
                                .background(RosterColor.tile, in: RoundedRectangle(cornerRadius: 6, style: .circular))
                            }.buttonStyle(.plain)
                        } else { Text(AttributedString(text[run.range])) }
                    }
                }
            } else { Text(text) }
        } else { Text(words) }
    }

    private func task(for url: URL?) -> AssistantTask? {
        guard let url, url.scheme == OpenLink.scheme, let model, case .item(let item, _) = OpenLink.parse(url) else { return nil }
        return model.tasks.first { $0.item == item || $0.id.value == item.value }
    }
}

struct RosterQuestion: View {
    let question: Question
    let piece: Item.ID
    @Environment(AssistantModel.self) private var model

    var body: some View {
        if question.text.isEmpty || question.answer != nil {
            answers
        } else {
            HugOrFill(most: 660) {
                VStack(alignment: .leading, spacing: 7) {
                    MarkdownText(text: question.text).font(.system(size: 13.5)).lineHeight(.exact(points: 19))
                        .padding(.trailing, 6)
                        .modifier(PieceMenu(words: PieceWords(of: piece, question.text)))
                        .accessibilityValue(question.waits ? AssistantWords.waitsForAnswer.said : "")
                    answers
                }
                .padding(.leading, 12).padding(.trailing, 10).padding(.top, 8).padding(.bottom, 10)
            }
            .foregroundStyle(RosterColor.ink)
            .background(RosterColor.bubble, in: RoundedRectangle(cornerRadius: 16, style: .circular))
            .rosterLandmark("transcript.question")
        }
    }

    private var answers: some View {
        RosterAnswers(choices: CardActionCopy.questionChoices(question.choices), chosen: question.answer,
                      keyed: !question.text.isEmpty) { model.answer(question.id, with: $0.id) }
    }
}

struct RosterAnswers: View {
    let choices: [Choice]
    let chosen: Choice.ID?
    let keyed: Bool
    let answer: (Choice) -> Void

    var body: some View {
        Flow(spacing: 6, lineSpacing: 6) {
            if chosen != nil {
                Text("You chose").font(.system(size: 12)).foregroundStyle(RosterColor.ink3).accessibilityHidden(true)
            }
            ForEach(Array(choices.enumerated()), id: \.element.id) { index, choice in
                if chosen == choice.id {
                    pill(choice, index: index)
                        .accessibilityLabel(AssistantWords.youChose.said(["answer": choice.title]))
                } else if chosen == nil {
                    Button { answer(choice) } label: { pill(choice, index: index) }
                        .buttonStyle(.plain).accessibilityLabel(choice.title)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(chosen == nil ? AssistantWords.waitsForAnswer.said : String(localized: "You chose"))
        .onKeyPress(characters: .letters, phases: .down) { press in
            let characters = press.characters.uppercased().utf8
            guard keyed, chosen == nil, press.modifiers.isSubset(of: [.shift, .capsLock]),
                  characters.count == 1, let key = characters.first,
                  (65...90).contains(key), choices.indices.contains(Int(key) - 65)
            else { return .ignored }
            answer(choices[Int(key) - 65])
            return .handled
        }
    }

    private func pill(_ choice: Choice, index: Int) -> some View {
        HStack(spacing: 7) {
            if keyed, index < 26, let code = UnicodeScalar(65 + index) {
                Text(String(Character(code))).font(.roster(size: 10.5, weight: 600))
                    .foregroundStyle(RosterColor.ink2).padding(.horizontal, 4)
                    .frame(minWidth: 17).frame(height: 17)
                    .background(RosterColor.tile, in: RoundedRectangle(cornerRadius: 5, style: .circular))
            }
            RosterLabel(choice.title, size: 12.5, weight: 500).lineHeight(.exact(points: 18))
        }
        .foregroundStyle(RosterColor.ink)
        .padding(.leading, keyed ? 6 : 12).padding(.trailing, 12).frame(minHeight: 28)
        .background(RosterColor.card, in: Capsule(style: .circular)).overlay { Capsule(style: .circular).strokeBorder(RosterColor.border) }
    }
}

struct RosterTaskRow: View {
    let line: TaskLine
    let important: Bool
    let before: Item.ID
    let chat: Chat
    @Environment(AssistantModel.self) private var model
    @Environment(OpenedTask.self) private var opened: OpenedTask?
    @Environment(\.wording) private var wording
    @Environment(\.rosterInspectorData) private var details

    var body: some View {
        let info = details.info(for: line.task, model: model)
        let task = model.tasks.first(where: { $0.id == line.task })
        let steps = info.steps
        let done = steps.filter { $0.state == .done }.count
        VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .top, spacing: 7) {
                Group {
                    if steps.isEmpty {
                        RosterIcon(icon, size: 12)
                    } else { RosterProgressRing(fraction: CGFloat(done) / CGFloat(steps.count)) }
                }
                .foregroundStyle(important ? RosterColor.accent : RosterColor.ink2)
                .frame(width: 18, height: 18)
                .background(important ? RosterColor.accentTint : RosterColor.tile, in: RoundedRectangle(cornerRadius: 5.5, style: .circular))
                TitleRun(spacing: 7, lineSpacing: 2) {
                    Button { model.showTasks(); opened?.open(line.task) } label: {
                        RosterLabel(line.title, size: 13, weight: 500)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel([line.title, important ? AssistantWords.important.said : nil, wording.line(line.state)]
                        .compactMap { $0 }.joined(separator: ", "))
                    .layoutValue(key: TitleRun.Part.self, value: .title)
                    if case .replies(let count) = line.state {
                        HStack(spacing: 7) {
                            Text("·").foregroundStyle(RosterColor.ink3).accessibilityHidden(true)
                            Button(wording.line(line.state) ?? "") { model.toggleReplies(of: line.task, under: before, in: chat) }
                                .buttonStyle(.plain).foregroundStyle(RosterColor.accent).font(.roster(size: 13, weight: 500))
                                .accessibilityLabel(model.repliesStandOpen(before) ? AssistantWords.hideReplies.said :
                                    AssistantWords.counted(count, one: .showReplyOne, many: .showReplyMany))
                        }
                    } else if let state = wording.line(line.state) {
                        Text("· \(state)").foregroundStyle(RosterColor.ink3).accessibilityHidden(true)
                    } else if let task {
                        HStack(spacing: 4) {
                            RosterLabel("· \(task.state.named.said.lowercased())" + (steps.isEmpty ? "" : " ·"), size: 13)
                            if !steps.isEmpty { RosterLabel("\(done) of \(steps.count)", size: 13, tabular: true) }
                        }
                        .foregroundStyle(RosterColor.ink3)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel([task.state.named.said, steps.isEmpty ? nil : "\(done) of \(steps.count)"]
                            .compactMap { $0 }.joined(separator: ", "))
                    }
                    if important {
                        HStack(spacing: 5) {
                            RoundedRectangle(cornerRadius: 1.5, style: .circular).frame(width: 6, height: 6).rotationEffect(.degrees(45))
                            Text(AssistantWords.important.said).font(.roster(size: 12, weight: 600))
                        }
                        .padding(.leading, 6).foregroundStyle(RosterColor.accent).accessibilityHidden(true)
                        .layoutValue(key: TitleRun.Part.self, value: .mark)
                    }
                    if !info.workers.isEmpty {
                        HStack(spacing: -3) {
                            ForEach(info.workers, id: \.self) { worker in RosterTaskWorker(chat: worker) }
                        }
                        .padding(.leading, 2)
                    }
                }
            }
            .font(.system(size: 13)).lineHeight(.exact(points: 18)).foregroundStyle(RosterColor.ink)
            if !steps.isEmpty { RosterChecklist(steps: steps, inlineNote: true) }
        }
    }

    private var icon: String {
        switch line.state {
        case .scheduled: "i-repeat"
        case .actedAlone: "i-check"
        case .replies: "i-eye"
        case .none: "i-file"
        }
    }
}

private struct RosterTaskWorker: View {
    let chat: Chat
    @Environment(AssistantModel.self) private var model
    @Environment(\.rosterHoveredAgent) private var pictured
    @Environment(\.wording) private var wording
    @State private var hovering = false

    var body: some View {
        if case .subAgent(let id) = chat, let agent = model.subAgent(id) {
            let summary = RosterChatSummary(agent: agent, conversation: model.conversation(chat), wording: wording)
            Button { model.open(chat) } label: { RosterTile(summary.presence, size: .x) }
                .buttonStyle(.plain).accessibilityLabel(agent.title)
                .overlay {
                    RoundedRectangle(cornerRadius: 5, style: .circular).inset(by: -0.75).stroke(RosterColor.ground, lineWidth: 1.5).allowsHitTesting(false)
                }
                .overlay {
                    if hovering || pictured == id {
                        GeometryReader { area in
                            HStack(spacing: 5) {
                                RosterLabel(agent.role, size: 12, weight: 600)
                                if !summary.preview.isEmpty {
                                    RosterLabel("·", size: 12).opacity(0.6)
                                    RosterLabel(summary.preview, size: 12).lineLimit(1)
                                }
                            }
                            .font(.system(size: 12)).foregroundStyle(RosterColor.tipInk)
                            .padding(.horizontal, 9).frame(height: 24).fixedSize()
                            .background(RosterColor.tip, in: RoundedRectangle(cornerRadius: 7, style: .circular))
                            .rosterShadow(.m, cornerRadius: 7)
                            .rosterLandmark("transcript.workerTip")
                            .offset(x: area.size.width + 9, y: (area.size.height - 24) / 2)
                            .allowsHitTesting(false).accessibilityHidden(true)
                        }
                    }
                }
                .overlay(alignment: .topLeading) {
                    if pictured == id { RosterCursor().offset(x: 10, y: 10).allowsHitTesting(false) }
                }
                .onHover { hovering = $0 }
        } else {
            Button { model.open(chat) } label: { RosterTile(.main, size: .x) }
                .buttonStyle(.plain).accessibilityLabel(AssistantWords.assistant.said)
        }
    }


}

struct RosterEventRow: View {
    let activity: Item.Activity
    var showSchedule: (() -> Void)?
    @Environment(AssistantModel.self) private var model

    var body: some View {
        HStack(spacing: 7) {
            switch activity {
            case let .scheduled(title, detail):
                RosterIcon("i-alarm", size: 14)
                Text("Scheduled")
                Text("·")
                Button { if let showSchedule { showSchedule() } else { model.showTasks(.scheduled) } } label: { tag(title) }.buttonStyle(.plain)
                Text("·")
                Text(detail)
            case .started(let id):
                RosterIcon("i-plus", size: 14)
                Text("Started a sub-agent")
                if let agent = model.subAgent(id) {
                    Text("·")
                    Button { model.open(.subAgent(id)) } label: {
                        HStack(spacing: 4) {
                            RosterPresenceMark(.working, size: 11).frame(width: 12, height: 14)
                            Text(agent.title)
                        }
                        .padding(.leading, 4).padding(.trailing, 6).frame(height: 18)
                        .foregroundStyle(RosterColor.ink2).font(.roster(size: 12.5, weight: 500))
                        .background(RosterColor.tile, in: RoundedRectangle(cornerRadius: 6, style: .circular))
                    }.buttonStyle(.plain)
                    if !agent.role.isEmpty { Text("·"); Text(agent.role) }
                }
            }
        }
        .lineLimit(1).font(.system(size: 12.5)).lineHeight(.exact(points: 18))
        .foregroundStyle(RosterColor.ink3).padding(.leading, 2)
    }

    private func tag(_ title: String) -> some View {
        Text(title).font(.roster(size: 12.5, weight: 500)).foregroundStyle(RosterColor.ink2)
            .padding(.horizontal, 6).frame(height: 18)
            .background(RosterColor.tile, in: RoundedRectangle(cornerRadius: 6, style: .circular))
    }
}

/// Chat's schedule resource carries its live actions. Its tag reveals the same resource and actions.
struct RosterScheduledEvent: View {
    let card: EventCard
    @Environment(\.wording) private var wording
    @State private var showing = false

    var body: some View {
        let timing = card.automation.next.map { wording.mark($0) } ?? card.automation.summary
        RosterEventRow(activity: .scheduled(title: card.automation.title, detail: timing), showSchedule: { showing = true })
            .popover(isPresented: $showing) {
                VStack(alignment: .leading, spacing: 8) {
                    AutomationCardView(card: card)
                }
                .frame(idealWidth: 360, maxWidth: 460).padding(12)
            }
    }
}

struct RosterReviewRow: View {
    let ready: Int
    @Environment(AssistantModel.self) private var model
    var body: some View {
        HStack(spacing: 9) {
            RosterIcon("i-eye", size: 12).foregroundStyle(RosterColor.accent)
                .frame(width: 18, height: 18)
                .background(RosterColor.accentTint, in: RoundedRectangle(cornerRadius: 5.5, style: .circular))
            Text(AssistantWords.counted(ready, one: .readyOne, many: .readyMany)).font(.roster(size: 13, weight: 500))
            Spacer()
            Button { model.showTasks() } label: {
                HStack(spacing: 2) {
                    Text(AssistantWords.seeAllTasks.said).font(.roster(size: 12.5, weight: 500))
                    RosterIcon("i-cr", size: 14)
                }
                .frame(height: 32).padding(.leading, 8).padding(.trailing, 4).contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(RosterColor.ink2).accessibilityLabel(AssistantWords.seeAllTasks.said)
        }
        .foregroundStyle(RosterColor.ink).padding(.leading, 7).padding(.trailing, 8)
        .frame(maxWidth: 548).frame(height: 32)
        .overlay { RoundedRectangle(cornerRadius: 10, style: .circular).strokeBorder(RosterColor.hairline).allowsHitTesting(false) }
        .rosterLandmark("transcript.review")
    }
}
#endif
