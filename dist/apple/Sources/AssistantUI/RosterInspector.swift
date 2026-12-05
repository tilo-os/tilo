#if os(macOS)
import AssistantCore
import SwiftUI

/// The right column follows the current chat; a selected task takes precedence.
struct RosterInspector: View {
    let close: () -> Void
    @Environment(AssistantModel.self) private var model
    @Environment(OpenedTask.self) private var opened: OpenedTask?

    var body: some View {
        HStack(spacing: 0) {
            RosterColor.hairline.frame(width: 1)
            Group {
                if let id = opened?.id {
                    RosterTaskInspector(id: id, close: dismiss).id(id)
                } else if case .subAgent(let id) = model.chat, let agent = model.subAgent(id) {
                    RosterAgentInspector(agent: agent, close: dismiss).id(id)
                } else {
                    RosterTasksList(close: dismiss)
                }
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }.foregroundStyle(RosterColor.ink).background(RosterColor.panel)
    }

    private func dismiss() {
        opened?.isShown = false
        close()
    }
}

private struct RosterTasksList: View {
    let close: () -> Void
    @Environment(AssistantModel.self) private var model
    @Environment(OpenedTask.self) private var opened: OpenedTask?
    @Environment(\.rosterInspectorData) private var data
    @State private var adding = false
    @State private var title = ""
    @FocusState private var focusAdd: Bool

    private var screens: [SubAgent] {
        model.activeSubAgents.filter { $0.live != nil || data.agents[$0.id]?.screen != nil }
    }

    private var groups: [AssistantTask.State] {
        switch model.panelTab {
        case .active: [.readyForReview, .needsInput, .inProgress]
        case .resolved: [.resolved]
        case .upNext: [.upNext]
        case .scheduled: []
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            RosterInspectorHeader(title: AssistantWords.tasks.said) {
                if adding { adding = false; title = "" }
                else { close() }
            }
            HStack(spacing: 2) {
                ForEach(AssistantModel.PanelTab.allCases, id: \.self) { tab in
                    let on = tab == model.panelTab
                    Button { model.panelTab = tab } label: {
                        Text(label(tab).said).font(.roster(size: 12.5, weight: 500)).lineLimit(1).fixedSize()
                            .padding(.horizontal, 10).frame(height: 26)
                            .foregroundStyle(on ? RosterColor.ink : RosterColor.ink2)
                            .background(on ? RosterColor.select : .clear, in: RoundedRectangle(cornerRadius: 8, style: .circular))
                            .contentShape(Rectangle())
                    }.buttonStyle(.plain).accessibilityAddTraits(on ? .isSelected : [])
                        .accessibilityValue(tabValue(tab))
                }
            }.padding(.horizontal, 12).padding(.bottom, 2)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if model.panelTab == .scheduled { schedules }
                    else {
                        if model.panelTab != .resolved, !model.proposals.isEmpty { ProposedTasksPanelSection() }
                        let populated = groups.filter { !model.tasks($0).isEmpty }
                        let workers = Dictionary(grouping: model.subAgents.compactMap { agent in
                            agent.task.map { ($0, Chat.subAgent(agent.id)) }
                        }, by: { $0.0 }).mapValues { $0.map(\.1) }
                        ForEach(populated, id: \.self) { state in
                            let rows = model.tasks(state)
                            RosterInspectorHeading(name: state.named.said, count: String(rows.count), top: state == populated.first ? 10 : 16)
                            ForEach(rows) { task in
                                Button { open(task) } label: {
                                    RosterInspectorTaskRow(task: task, info: data.tasks[task.id] ?? .init(workers: workers[task.id] ?? [], steps: task.steps))
                                }.buttonStyle(.plain).accessibilityHint(AssistantWords.opensTask.said)
                            }
                        }
                        if populated.isEmpty && (model.proposals.isEmpty || model.panelTab == .resolved) {
                            let empty: AssistantWords = model.panelTab == .active ? .nothingActive : (model.panelTab == .resolved ? .nothingResolved : .nothingUpNext)
                            emptyText(empty)
                            if model.panelTab == .active, model.setup == .ready, !model.isInSetupProcess {
                                ProposeTasksPromptButton(compact: true).padding(.horizontal, 6)
                            }
                        }
                        if model.panelTab == .upNext || adding { addTask }
                    }
                }.padding(.horizontal, 12).frame(maxWidth: .infinity, alignment: .leading)
            }
            if model.panelTab == .active, !screens.isEmpty { RosterScreenDock(agents: screens) }
        }
        .contextMenu { Button(AssistantWords.addTask.said) { startAdding() } }
        .accessibilityAction(named: AssistantWords.addTask.said, startAdding)
        .accessibilityElement(children: .contain).accessibilityLabel(AssistantWords.tasks.said)
    }

    private func open(_ task: AssistantTask) {
        if let opened {
            if task.state == .readyForReview { opened.review(task.id) }
            else { opened.open(task.id) }
        }
        else if let item = task.item { model.show(item) }
    }

    private func tabValue(_ tab: AssistantModel.PanelTab) -> String {
        if tab == .active {
            let working = model.tasks.contains(where: \.isActivelyWorking) ? AssistantWords.atWork.said : nil
            let waiting = model.waiting > 0 ? AssistantWords.waitingCount.said(["count": String(model.waiting)]) : nil
            return [working, waiting].compactMap { $0 }.joined(separator: ", ")
        }
        let count = model.tasks(.upNext).count
        return tab == .upNext && count > 0 ? String(count) : ""
    }

    private func label(_ tab: AssistantModel.PanelTab) -> AssistantWords {
        switch tab { case .active: .active; case .upNext: .upNext; case .scheduled: .scheduled; case .resolved: .resolved }
    }

    private func emptyText(_ text: AssistantWords) -> some View {
        Text(text.said).font(.system(size: 12.5)).foregroundStyle(RosterColor.ink2)
            .padding(.horizontal, 6).padding(.vertical, 16)
    }

    @ViewBuilder private var schedules: some View {
        let scheduled = model.automations.filter { $0.sort == .scheduled }
        let events = model.automations.filter { $0.sort == .event }
        if scheduled.isEmpty && events.isEmpty { emptyText(.nothingScheduled) }
        if !scheduled.isEmpty {
            RosterInspectorHeading(name: AssistantWords.scheduled.said, count: String(scheduled.count), top: 10)
            ForEach(scheduled) { row in AutomationRow(automation: row, isLast: row.id == scheduled.last?.id) }
        }
        if !events.isEmpty {
            RosterInspectorHeading(name: AssistantWords.events.said, count: String(events.count), top: scheduled.isEmpty ? 10 : 16)
            ForEach(events) { row in AutomationRow(automation: row, isLast: row.id == events.last?.id) }
        }
    }

    @ViewBuilder private var addTask: some View {
        if adding {
            HStack {
                TextField(AssistantWords.addTaskField.said, text: $title).textFieldStyle(.roundedBorder)
                    .focused($focusAdd).onSubmit(submit)
                Button(AssistantWords.add.said, action: submit).disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }.padding(6)
        } else {
            Button(AssistantWords.addTask.said, action: startAdding).buttonStyle(.plain)
                .foregroundStyle(RosterColor.accent).padding(6)
        }
    }

    private func startAdding() {
        model.panelTab = .upNext
        adding = true
        focusAdd = true
    }

    private func submit() {
        let value = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return }
        model.addTask(value)
        adding = false
        title = ""
    }
}

private struct RosterInspectorTaskRow: View {
    let task: AssistantTask
    let info: RosterTaskInfo

    private var done: Int { info.completedSteps ?? info.steps.filter { $0.state == .done }.count }
    private var total: Int { info.totalSteps ?? info.steps.count }
    private var progress: CGFloat { total > 0 ? CGFloat(done) / CGFloat(total) : 0 }
    private var subtitle: String? {
        if let note = task.note, !note.isEmpty { return note }
        return total > 0 ? "\(done) of \(total) steps" : nil
    }

    var body: some View {
        let attention = task.state == .needsInput || task.state == .readyForReview
        HStack(spacing: 10) {
            RosterTaskStatusGlyph(state: task.state, progress: progress, size: 15)
                .foregroundStyle(attention ? RosterColor.accent : RosterColor.ink2)
                .frame(width: 28, height: 28)
                .background(attention ? RosterColor.accentTint : RosterColor.tile, in: RoundedRectangle(cornerRadius: 8, style: .circular))
            VStack(alignment: .leading, spacing: 0) {
                Text(task.title).font(.system(size: 13)).lineLimit(1).frame(height: 18)
                if let subtitle { Text(subtitle).font(.system(size: 12)).foregroundStyle(RosterColor.ink3).lineLimit(1).frame(height: 16) }
            }.frame(maxWidth: .infinity, alignment: .leading)
            if task.isImportant {
                HStack(spacing: 5) {
                    RoundedRectangle(cornerRadius: 1.5, style: .circular).frame(width: 6, height: 6).rotationEffect(.degrees(45))
                    Text(AssistantWords.important.said).font(.roster(size: 12, weight: 600))
                }.foregroundStyle(RosterColor.accent).fixedSize()
            } else if task.isActivelyWorking || (task.state == .inProgress && !info.workers.isEmpty) {
                RosterTile(.working, size: .x)
            }
        }
        .padding(.horizontal, 6).padding(.vertical, 5).contentShape(Rectangle())
        .accessibilityElement(children: .combine).accessibilityValue(task.state.named.said)
    }
}

struct RosterTaskStatusGlyph: View {
    var state: AssistantTask.State
    var progress: CGFloat
    var size: CGFloat

    var body: some View {
        switch state {
        case .inProgress: RosterProgressRing(fraction: progress, size: size)
        case .needsInput: RosterPresenceMark(.waiting, size: size + 2)
        case .readyForReview: RosterIcon("i-eye", size: size)
        case .resolved: RosterIcon("i-check", size: size)
        case .upNext: Circle().strokeBorder(RosterColor.border, lineWidth: 1.5).frame(width: size * 0.75, height: size * 0.75)
        }
    }
}
#endif
