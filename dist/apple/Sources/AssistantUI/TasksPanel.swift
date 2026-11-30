import AssistantCore
import SwiftUI

public struct TasksPanel: View {
    private let close: () -> Void
    @Environment(AssistantModel.self) private var model; @Environment(OpenedTask.self) private var opened: OpenedTask?; @Environment(\.wording) private var wording
    @State private var adds = false; @State private var title = ""; @FocusState private var writes: Bool
    public init(close: @escaping () -> Void) { self.close = close }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            head; TaskTabs(); if adds { addField }
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    switch model.panelTab { case .active: active; case .upNext: upNext; case .scheduled: scheduled; case .resolved: resolved }
                }.frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.bottom, 20)
            }
        }.padding(.top, 12).accessibilityElement(children: .contain).accessibilityLabel(AssistantWords.tasks.said)
    }

    private var head: some View {
        HStack(spacing: 4) {
            Text(AssistantWords.tasks.said).font(.title15).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader); Spacer(minLength: 0)
            Button { if adds { putAwayField() } else { adds = true; writes = true } } label: {
                Glyph(.plus).frame(width: 28, height: 28).background(adds ? Token.raised : Token.clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous)).contentShape(Rectangle())
            }.accessibilityLabel(AssistantWords.addTask.said).tip(AssistantWords.addTask.said)
            Button { if adds { putAwayField() } else { close() } } label: { Glyph(.x).frame(width: 28, height: 28).contentShape(Rectangle()) }
                .accessibilityLabel(AssistantWords.close.said).tip(AssistantWords.close.said).keyboardShortcut(.cancelAction)
        }.buttonStyle(.plain).foregroundStyle(Token.ink2).padding(.leading, 16).padding(.trailing, 10)
    }

    private var addField: some View {
        HStack(spacing: 8) {
            TextField(AssistantWords.addTaskField.said, text: $title).textFieldStyle(.plain).font(.body14).focused($writes).onSubmit(add)
            Button(AssistantWords.add.said, action: add).buttonStyle(BoxButtonStyle(isMain: true)).disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }.padding(.leading, 10).padding(.trailing, 5).padding(.vertical, 5).background(Token.raised, in: RoundedRectangle(cornerRadius: Measure.rowRadius, style: .continuous)).padding(.horizontal, 16)
    }

    private func add() { let asked = title.trimmingCharacters(in: .whitespacesAndNewlines); guard !asked.isEmpty else { return }; model.addTask(asked); putAwayField(); model.panelTab = .upNext }
    private func putAwayField() { adds = false; writes = false; title = "" }
    private func open(_ task: AssistantTask) { if let opened { opened.open(task.id) } else if let item = task.item { model.show(item) } }

    private var activeGroups: [(state: AssistantTask.State, tasks: [AssistantTask])] {
        ([AssistantTask.State.needsInput, .readyForReview].sorted { !model.tasks($0).isEmpty && model.tasks($1).isEmpty } + [.inProgress]).map { s in
            let t = model.tasks(s); return s == .inProgress ? (s, t.filter(\.isActivelyWorking) + t.filter { !$0.isActivelyWorking }) : (s, t)
        }
    }

    @ViewBuilder private var active: some View {
        let groups = activeGroups
        if !model.proposals.isEmpty { ProposedTasksPanelSection() }
        if model.proposals.isEmpty, groups.allSatisfy({ $0.tasks.isEmpty }) { EmptyPane(words: .nothingActive) { if model.setup == .ready, !model.isInSetupProcess { ProposeTasksPromptButton(compact: true) } } }
        ForEach(groups, id: \.state) { g in if !g.tasks.isEmpty { SectionHead(name: g.state.named.said, count: g.tasks.count); ForEach(g.tasks) { t in TaskRow(task: t) { open(t) } } } }
    }

    @ViewBuilder private var upNext: some View {
        if !model.proposals.isEmpty { ProposedTasksPanelSection() }
        let tasks = model.tasks(.upNext)
        if tasks.isEmpty, model.proposals.isEmpty { EmptyPane(words: .nothingUpNext) { EmptyView() } }
        if !tasks.isEmpty { SectionHead(name: AssistantWords.upNext.said, count: tasks.count); ForEach(tasks) { t in TaskRow(task: t) { open(t) } } }
    }

    @ViewBuilder private var resolved: some View {
        let tasks = model.tasks(.resolved)
        if tasks.isEmpty { EmptyPane(words: .nothingResolved) { EmptyView() } }
        if !tasks.isEmpty { SectionHead(name: AssistantWords.resolved.said, count: tasks.count); ForEach(tasks) { t in TaskRow(task: t) { open(t) } } }
    }

    @ViewBuilder private var scheduled: some View {
        let timed = model.automations.filter { $0.sort == .scheduled }, events = model.automations.filter { $0.sort == .event }
        if timed.isEmpty, events.isEmpty { EmptyPane(words: .nothingScheduled) { EmptyView() } }
        if !timed.isEmpty { SectionHead(name: AssistantWords.scheduled.said, count: timed.count); ForEach(timed) { AutomationRow(automation: $0, isLast: $0.id == timed.last?.id) } }
        if !events.isEmpty { SectionHead(name: AssistantWords.events.said, count: events.count); ForEach(events) { AutomationRow(automation: $0, isLast: $0.id == events.last?.id) } }
    }
}

private struct TaskTabs: View {
    @Environment(AssistantModel.self) private var model; @Environment(\.colorScheme) private var scheme
    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 2) { ForEach(AssistantModel.PanelTab.allCases, id: \.self) { segment($0, fills: true) } }.padding(2).background(Token.raised, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            Flow(spacing: 2, lineSpacing: 2) { ForEach(AssistantModel.PanelTab.allCases, id: \.self) { segment($0, fills: false) } }
        }.padding(.horizontal, 16)
    }

    private func segment(_ tab: AssistantModel.PanelTab, fills: Bool) -> some View {
        let isOn = model.panelTab == tab, works = tab == .active && model.tasks.contains(where: \.isActivelyWorking)
        let waits = tab == .active ? model.waiting : 0, queued = tab == .upNext ? model.tasks(.upNext).count : 0
        let tabName = (tab == .active ? AssistantWords.active : tab == .upNext ? .upNext : tab == .scheduled ? .scheduled : .resolved).said
        return Button { model.panelTab = tab } label: {
            HStack(spacing: 5) {
                if works { WritingDots(writes: true, dot: 2, pitch: 3, lift: 1.8).frame(width: 8, height: 8) }
                Text(tabName).font(.tilo(13, isOn ? .medium : .regular, relativeTo: .callout)).foregroundStyle(isOn ? Token.ink : Token.ink2).lineLimit(1).fixedSize()
                if waits > 0 { CountBadge(count: waits) }
                if queued > 0 { Text(String(queued)).font(.small12).monospacedDigit().foregroundStyle(Token.ink3).fixedSize() }
            }
            .padding(.horizontal, fills ? 4 : 10).frame(maxWidth: fills ? .infinity : nil, minHeight: 26)
            .background { if isOn { RoundedRectangle(cornerRadius: 7, style: .continuous).fill(fills ? Token.lifted : Token.raised).shadow(color: fills && scheme == .light ? Token.shadowNear.color(scheme) : .clear, radius: 1, y: 1) } }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(tabName)
        .accessibilityValue([works ? AssistantWords.atWork.said : nil, waits > 0 ? AssistantWords.waitingCount.said(["count": String(waits)]) : nil, queued > 0 ? String(queued) : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

private struct SectionHead: View {
    let name: String; let count: Int
    var body: some View { HStack(spacing: 8) { Text(name).foregroundStyle(Token.ink2); Text(String(count)).monospacedDigit().foregroundStyle(Token.ink3) }.font(.small125).padding(.top, 14).padding(.bottom, 4).accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader) }
}

private struct EmptyPane<Action: View>: View {
    let words: AssistantWords; @ViewBuilder var action: Action
    var body: some View { VStack(spacing: 12) { Text(words.said).font(.body14).foregroundStyle(Token.ink2).multilineTextAlignment(.center); action }.frame(maxWidth: .infinity).padding(.top, 40).padding(.bottom, 8) }
}

private struct TaskRow: View {
    let task: AssistantTask; let open: () -> Void; @Environment(\.dynamicTypeSize) private var textSize
    var body: some View {
        let isResolved = task.state == .resolved
        Button(action: open) {
            HStack(alignment: .top, spacing: 10) {
                TaskStatusBox(state: task.state, works: task.isActivelyWorking)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(task.title).font(.tilo(14, isResolved ? .regular : .medium)).foregroundStyle(isResolved ? Token.ink2 : Token.ink)
                            .lineLimit(textSize.isAccessibilitySize ? 6 : 3).multilineTextAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                        if let n = task.numbered { Text(n).font(.small12).monospacedDigit().foregroundStyle(Token.ink3).fixedSize() }
                    }.frame(minHeight: 26)
                    if task.isActivelyWorking { WorkingMark(since: task.workingSince) }
                    if task.isImportant { ImportantMark() }
                    if let note = task.note, !note.isEmpty {
                        Text(note).font(.small125).foregroundStyle(task.state == .needsInput ? Token.ink2 : Token.ink3).lineLimit(textSize.isAccessibilitySize ? 6 : 3).multilineTextAlignment(.leading)
                    }
                }
            }.padding(.vertical, 6)
        }
        .buttonStyle(RowLift()).accessibilityElement(children: .combine)
        .accessibilityValue(task.isActivelyWorking ? AssistantWords.atWork.said : task.state.named.said).accessibilityHint(AssistantWords.opensTask.said)
    }
}

private struct AutomationRow: View {
    let automation: Automation; let isLast: Bool; @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording
    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Glyph(automation.sort == .scheduled ? .clock : .bolt).foregroundStyle(Token.ink2).frame(width: 26, height: 26).background(Token.raised, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            Button { model.begin("\(automation.title): ") } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(automation.title).font(.tilo(14, .medium)).foregroundStyle(automation.isOn ? Token.ink : Token.ink2).multilineTextAlignment(.leading).frame(minHeight: 26, alignment: .leading)
                    Text(automation.summary).font(.tilo(13, relativeTo: .callout)).foregroundStyle(Token.ink2).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
                    let tags = wording.tags(automation); if !tags.isEmpty { Flow(spacing: 6, lineSpacing: 6) { ForEach(tags, id: \.self) { Tag(words: $0) } }.padding(.top, 4) }
                    Text(AssistantWords.changeInChat.said).font(.small125).foregroundStyle(Token.asst).padding(.top, 4)
                }.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityHint(AssistantWords.changeByTelling.said)
            Toggle(automation.title, isOn: Binding(get: { automation.isOn }, set: { model.setOn($0, for: automation.id) })).toggleStyle(SwitchLook()).labelsHidden().padding(.top, 4)
        }.padding(.vertical, 10).bottomHairline(!isLast)
    }
}

struct SwitchLook: ToggleStyle { func makeBody(configuration: Configuration) -> some View { SwitchLookBody(configuration: configuration) } }
private struct SwitchLookBody: View {
    let configuration: ToggleStyle.Configuration; @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        Button { configuration.isOn.toggle() } label: {
            Capsule().fill(configuration.isOn ? Token.on : Token.ink3).frame(width: 30, height: 18)
                .overlay(alignment: configuration.isOn ? .trailing : .leading) { Circle().fill(Token.onColour).frame(width: 14, height: 14).padding(2) }
                .animation(reduced ? nil : .easeOut(duration: Motion.fast), value: configuration.isOn).contentShape(Rectangle().inset(by: -6))
        }.buttonStyle(.plain).accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label } }
    }
}
