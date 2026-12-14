#if os(macOS)
import AssistantCore
import SwiftUI

/// Offscreen images of the content view omit the enclosing NSWindow and its controls.
extension EnvironmentValues {
    @Entry public var rosterPicturedWindow = false
}

struct RosterSidebar: View {
    let chose: () -> Void
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording
    @Environment(\.rosterPicturedWindow) private var pictured
    @State private var searches = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            toolbar
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 1) {
                    row(for: nil).rosterLandmark("sidebar.main")
                    ForEach(model.recentThreads) { thread in
                        row(for: nil, thread: thread)
                    }
                    HStack(spacing: 6) {
                        Text(AssistantWords.subAgents.said).font(.roster(size: 11.5, weight: 600))
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityValue(String(model.subAgents.count))
                        Text(String(model.subAgents.count)).font(.roster(size: 11.5, weight: 500)).monospacedDigit()
                            .accessibilityHidden(true)
                        Spacer(minLength: 0)
                        RosterToolbarButton("i-plus", label: AssistantWords.newSubAgent.said, side: 24) {
                            model.asksForJob = true
                        }
                    }
                    .font(.system(size: 11.5))
                    .foregroundStyle(RosterColor.ink3)
                    .padding(.leading, 8).padding(.trailing, 6)
                    .frame(height: 30).padding(.top, 10)
                    ForEach(model.subAgents) { agent in
                        if agent.id == model.subAgents.first?.id {
                            row(for: agent).rosterLandmark("sidebar.agent.0")
                        } else {
                            row(for: agent)
                        }
                    }
                }
                .padding(.horizontal, 8).padding(.top, 2)
            }
            .scrollIndicators(.never)
            if let person = model.person {
                footer(person)
                BuildLine(inList: true)
            }
        }
        .padding(.trailing, 1)
        .background(RosterColor.sidebar)
        .overlay(alignment: .trailing) { RosterColor.hairline.frame(width: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(AssistantWords.sidebar.said)
    }

    private var toolbar: some View {
        HStack(spacing: 0) {
            ZStack {
                if pictured {
                    HStack(spacing: 8) {
                        let lights = [RosterColor.tlR, RosterColor.tlY, RosterColor.tlG]
                        ForEach(lights.indices, id: \.self) { index in
                            Circle().fill(lights[index])
                                .overlay { Circle().strokeBorder(RosterColor.tlEdge, lineWidth: 0.5) }
                                .frame(width: 12, height: 12)
                        }
                    }
                }
            }
            .frame(width: 52).accessibilityHidden(true)
            Button {
                model.place = .assistantView
                chose()
            } label: {
                HStack(spacing: 7) {
                    RosterIcon("tilo", size: 17)
                    Text(AssistantWords.assistant.said).font(.roster(size: 14, weight: 600))
                }.contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(RosterColor.ink)
            .accessibilityLabel(AssistantWords.assistantView.said)
            .help(AssistantWords.assistantView.said)
            .padding(.leading, 18)
            Spacer(minLength: 0)
            RosterToolbarButton("i-search", label: AssistantWords.search.said) { searches = true }
                .keyboardShortcut("f", modifiers: .command)
                .popover(isPresented: $searches) { SearchList { chose() } }
            RosterToolbarButton("i-pl", label: AssistantWords.hideSidebar.said, help: String(localized: "Hide the sidebar")) { model.showsSidebar = false }
        }
        .padding(.leading, 20).padding(.trailing, 10)
        .frame(height: 52)
        .background { Rectangle().fill(.clear).contentShape(Rectangle()).gesture(WindowDragGesture()) }
    }

    private func row(for agent: SubAgent?, thread: AssistantThread? = nil) -> some View {
        let chat = agent.map { Chat.subAgent($0.id) } ?? thread.map { Chat.thread($0.id) } ?? .main
        let info = RosterChatSummary(agent: agent, conversation: model.conversation(chat), wording: wording, thread: thread)
        return RosterRow(info: info, selected: model.place == .chat(chat)) {
            model.open(chat)
            chose()
        }
        .accessibilityLabel(agent.map { [$0.title, $0.role, wording.state($0)].filter { !$0.isEmpty }.joined(separator: ", ") } ?? thread?.title ?? AssistantWords.mainChat.said)
        .accessibilityValue(model.isWriting(chat) ? AssistantWords.answering.said : "")
        .accessibilityHint(info.preview)
        .contextMenu {
            if let agent, agent.state == .working || agent.state == .needsYou {
                Button(AssistantWords.stop.said, role: .destructive) { model.stop(agent.id) }
            }
        }
    }

    private func footer(_ person: Person) -> some View {
        Menu {
            Button(AssistantWords.assistantView.said) { model.place = .assistantView; chose() }
            Button(AssistantWords.signOut.said, role: .destructive) { model.signOut() }
        } label: {
            HStack(spacing: 10) {
                Text(person.initials)
                    .font(.roster(size: 10.5, weight: 600)).tracking(0.21)
                    .foregroundStyle(RosterColor.meInk)
                    .frame(width: 28, height: 28).background(RosterColor.me, in: Circle())
                VStack(alignment: .leading, spacing: 0) {
                    Text(person.name).font(.roster(size: 13, weight: 600))
                        .foregroundStyle(RosterColor.ink).frame(height: 16)
                    HStack(spacing: 3) {
                        Text(person.workspace).font(.system(size: 11.5))
                        RosterIcon("i-ud", size: 12)
                    }
                    .foregroundStyle(RosterColor.ink3).frame(height: 16)
                }
                Spacer(minLength: 0)
            }
            .lineLimit(1)
            .padding(.leading, 16).padding(.trailing, 10)
            .frame(height: 55).padding(.top, 1)
            .contentShape(Rectangle())
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(person.name), \(person.workspace)")
        }
        .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden)
        .accessibilityLabel("\(person.name), \(person.workspace)")
        .overlay(alignment: .top) { RosterColor.hairline.frame(height: 1) }
    }
}

private struct RosterRow: View {
    let info: RosterChatSummary
    let selected: Bool
    let open: () -> Void
    @State private var hovered = false

    var body: some View {
        let hasPreview = !info.preview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        Button(action: open) {
            HStack(alignment: hasPreview ? .top : .center, spacing: 10) {
                RosterTile(info.presence)
                VStack(alignment: .leading, spacing: 0) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(info.name)
                            .font(.roster(size: 13, weight: info.past ? 500 : 600))
                            .foregroundStyle(info.past ? RosterColor.ink2 : RosterColor.ink)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if !info.time.isEmpty {
                            Text(info.time).font(.system(size: 11.5)).monospacedDigit()
                                .foregroundStyle(selected ? RosterColor.ink2 : RosterColor.ink3).fixedSize()
                        }
                    }.frame(height: 17)
                    HStack(spacing: 5) {
                        if !info.role.isEmpty {
                            Text(info.role).font(.roster(size: 11.5, weight: 500)).foregroundStyle(RosterColor.ink2)
                            Text("·").foregroundStyle(RosterColor.ink3)
                        }
                        Text(info.state)
                            .font(.roster(size: 11.5, weight: info.needsYou ? 600 : 400))
                            .foregroundStyle(info.needsYou ? RosterColor.accent : selected ? RosterColor.ink2 : RosterColor.ink3)
                    }
                    .font(.system(size: 11.5)).frame(height: 15).padding(.top, 1)
                    if hasPreview {
                        Text(info.preview).font(.system(size: 12.5))
                            .foregroundStyle(info.needsYou ? RosterColor.ink : info.past ? RosterColor.ink3 : RosterColor.ink2)
                            .frame(height: 17).padding(.top, 2)
                    }
                }
                .lineLimit(1).multilineTextAlignment(.leading)
            }
            .padding(.horizontal, 8).padding(.top, 8).padding(.bottom, 9)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? RosterColor.select : hovered ? RosterColor.hover : .clear, in: RoundedRectangle(cornerRadius: 10, style: .circular))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct RosterToolbarButton: View {
    let icon: String
    let label: String
    let helpText: String
    let side: CGFloat
    let selected: Bool
    let action: () -> Void
    @State private var hovered = false

    init(_ icon: String, label: String, help: String? = nil, side: CGFloat = 28, selected: Bool = false, action: @escaping () -> Void) {
        self.icon = icon
        self.label = label
        self.helpText = help ?? label
        self.side = side
        self.selected = selected
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            RosterIcon(icon)
                .foregroundStyle(selected ? RosterColor.ink : RosterColor.ink2)
                .frame(width: side, height: side)
                .background(selected ? RosterColor.select : hovered ? RosterColor.hover : .clear, in: RoundedRectangle(cornerRadius: 7, style: .circular))
                .contentShape(Rectangle())
        }.buttonStyle(.plain).onHover { hovered = $0 }.accessibilityLabel(label).help(helpText)
    }
}
#endif
