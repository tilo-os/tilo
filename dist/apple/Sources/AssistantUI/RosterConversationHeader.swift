#if os(macOS)
import AssistantCore
import SwiftUI

/// The same conversation supplies the row's three lines and the title above its transcript.
@MainActor
struct RosterChatSummary {
    let name, role, state, preview, time: String
    let presence: RosterPresence
    let needsYou, past: Bool
    let action: String?

    init(agent: SubAgent?, conversation: Conversation, wording: Wording, thread: AssistantThread? = nil) {
        let latest = conversation.items.last { item in
            guard item.activity == nil else { return false }
            return switch item.content {
            case .message(let message): !message.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            case .question(let question): !question.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            case .report, .brief, .reminder: !item.said.isEmpty
            default: false
            }
        }
        let turn = conversation.items.last { $0.message?.author == .assistant }?.message?.turn
        let working = conversation.isAnswering || turn != nil
        let currentAction: String? = switch turn?.now {
        case .step(let words)?: words.map(TurnLine.humanize)
        case .thinking(let words)?: words.isEmpty ? nil : words
        case .writing?: turn?.steps.last(where: { $0.outcome == .going }).map { TurnLine.humanize($0.words) }
        case nil: nil
        }
        let latestWords = latest?.notice ?? latest?.said ?? ""
        if let agent {
            name = agent.title
            role = agent.role
            needsYou = agent.state == .needsYou
            past = agent.state == .done || agent.state == .stopped
            action = currentAction
            switch agent.state {
            case .working:
                if case .thinking? = turn?.now {
                    presence = .thinking
                    state = AssistantWords.thinking.said.lowercased(with: wording.locale)
                } else {
                    presence = .working
                    state = wording.state(agent)
                }
            case .needsYou: presence = .waiting; state = wording.state(agent)
            case .done: presence = .done; state = wording.state(agent)
            case .failed: presence = .blocked; state = wording.state(agent)
            case .stopped: presence = .idle; state = wording.state(agent)
            }
            preview = latest?.notice ?? currentAction ?? latestWords
            let date = latest?.at ?? agent.started
            let justUpdated = (0..<60).contains(wording.now.timeIntervalSince(date))
            time = past ? "" : (working || agent.state == .working) && justUpdated ? String(localized: "now") : Self.clock(date, wording)
        } else {
            name = thread?.title ?? AssistantWords.assistant.said
            role = thread == nil ? AssistantWords.mainChat.said : AssistantWords.assistant.said
            state = working ? AssistantWords.working.said : String(localized: "idle")
            presence = working ? .mainWorking : .main
            needsYou = false
            past = false
            action = currentAction
            preview = currentAction ?? latestWords
            time = working ? String(localized: "now") : latest.map { Self.clock($0.at, wording) } ?? ""
        }
    }

    static func clock(_ date: Date, _ wording: Wording) -> String {
        let format = Date.FormatStyle(locale: wording.locale, calendar: wording.calendar, timeZone: wording.calendar.timeZone)
        return date.formatted(format.hour(.defaultDigits(amPM: .omitted)).minute(.twoDigits))
    }
}

struct RosterConversationHeader: View {
    @Environment(\.rosterDesktop) private var desktop
    @State private var compact = false
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording

    private var agent: SubAgent? {
        if case .subAgent(let id) = model.chat { return model.subAgent(id) }
        return nil
    }

    private var thread: AssistantThread? {
        if case .thread(let id) = model.chat { return model.threads[id] }
        return nil
    }

    var body: some View {
        let summary = RosterChatSummary(agent: agent, conversation: model.conversation(model.chat ?? .main),
                                        wording: wording, thread: thread)
        HStack(spacing: 10) {
            if !model.showsSidebar {
                RosterToolbarButton("i-pl", label: AssistantWords.showSidebar.said) { model.showsSidebar = true }
            }
            RosterTile(summary.presence, size: .m).rosterLandmark("header.badge")
            VStack(alignment: .leading, spacing: 1) {
                Text(model.chat == nil ? AssistantWords.assistantView.said : summary.name)
                    .font(.roster(size: 13.5, weight: 600))
                    .foregroundStyle(RosterColor.ink).frame(height: 16)
                    .accessibilityLabel(agent.map { "\($0.title), \(wording.header($0).spoken)" } ?? summary.name)
                    .accessibilityAddTraits(.isHeader)
                if model.chat != nil {
                    subtitle(summary).font(.system(size: 12)).frame(height: 16)
                }
            }
            .lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
            if model.place == .assistantView { WorkingTasksPill() }
            HStack(spacing: 2) {
                if let desktop {
                    if compact {
                        Menu {
                            Button("Recent chats") { desktop(.recent, model.chat) }
                            Button("New chat") { desktop(.newChat, model.chat) }
                            Button("Live views") { desktop(.live, model.chat) }
                        } label: { DesktopIcon("ellipsis", 17).frame(width: 28, height: 28) }
                        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                        .accessibilityLabel("Chats and live views").help("Chats and live views")
                    } else {
                        RosterToolbarButton("i-history", label: "Recent chats") { desktop(.recent, model.chat) }
                        DesktopTool(label: "New chat", icon: "plus.bubble", side: 28, size: 16) {
                            desktop(.newChat, model.chat)
                        }
                        RosterToolbarButton("i-layout-grid", label: "Live views") { desktop(.live, model.chat) }
                    }
                    DesktopTool(label: "Collapse to Ask Tilo", icon: "arrow.down.right.and.arrow.up.left",
                                side: 28, size: 16) { desktop(.ask, model.chat) }
                }
                RosterToolbarButton("i-pen", label: AssistantWords.newSubAgent.said) { model.asksForJob = true }
                if model.chat != nil {
                    RosterToolbarButton("i-pr", label: (model.showsPanel ? AssistantWords.hideTasks : AssistantWords.showTasks).said,
                                        help: model.showsPanel && model.stagedLive == nil ? String(localized: "Hide the panel") : String(localized: "Show the panel"),
                                        selected: model.showsPanel && model.stagedLive == nil) {
                        if model.stagedLive != nil {
                            model.putAwayStage()
                            model.showsPanel = true
                        } else {
                            model.showsPanel.toggle()
                        }
                    }
                }
            }
        }
        .padding(.leading, model.showsSidebar ? 28 : 90).padding(.trailing, 12)
        .frame(height: 51).padding(.bottom, 1)
        .onGeometryChange(for: Bool.self) { $0.size.width < 405 } action: { compact = $0 }
        .background { Rectangle().fill(RosterColor.ground).contentShape(Rectangle()).gesture(WindowDragGesture()) }
        .overlay(alignment: .bottom) { RosterColor.hairline.frame(height: 1) }
    }

    @ViewBuilder private func subtitle(_ summary: RosterChatSummary) -> some View {
        let offline = model.reach == .unreachable
        if !model.joinStops && (offline || model.isStarting) {
            HStack(spacing: 5) {
                if !summary.role.isEmpty {
                    Text(summary.role).font(.roster(size: 12, weight: 500)).foregroundStyle(RosterColor.ink2)
                    Text("·").accessibilityHidden(true)
                }
                if offline {
                    Button(action: model.retryConnection) {
                        HStack(spacing: 4) {
                            Text(AssistantWords.offline.said)
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 10, weight: .medium))
                        }
                        .contentShape(Rectangle().inset(by: -3))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(AssistantWords.tryAgain.said)
                    .accessibilityValue(AssistantWords.notReachable.said)
                    .help(AssistantWords.unreachable.said)
                } else {
                    Text(AssistantWords.pairing.said)
                }
            }
            .foregroundStyle(RosterColor.ink3)
        } else {
            Text(attributedSubtitle(summary))
                .accessibilityLabel([summary.role, summary.state, summary.action].compactMap { $0 }.joined(separator: ", "))
                .accessibilityHidden(agent != nil)
        }
    }

    private func attributedSubtitle(_ summary: RosterChatSummary) -> AttributedString {
        var line = AttributedString(summary.role)
        line.font = .roster(size: 12, weight: 500)
        line.foregroundColor = RosterColor.ink2
        let parts: [String]
        if let agent {
            let time = RosterChatSummary.clock(agent.started, wording)
            let started = agent.startedBy == .mainAgent ? String(localized: "started \(time) by the assistant") : wording.start(of: agent, at: time)
            parts = [agent.runsOn, started, AssistantWords.cannotReadMain.said]
        } else {
            parts = [summary.state, summary.action].compactMap { $0 }
        }
        for part in parts where !part.isEmpty {
            var next = AttributedString((line.characters.isEmpty ? "" : "  ·  ") + part)
            next.foregroundColor = RosterColor.ink3
            line += next
        }
        return line
    }
}
#endif
