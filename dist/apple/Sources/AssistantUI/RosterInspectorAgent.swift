#if os(macOS)
import AssistantCore
import SwiftUI

struct RosterAgentInspector: View {
    let agent: SubAgent
    let close: () -> Void
    @Environment(AssistantModel.self) private var model
    @Environment(\.rosterInspectorData) private var data
    @Environment(\.wording) private var wording
    @Environment(\.liveThingView) private var draw
    @State private var expanded = false

    private var info: RosterAgentInfo { data.agents[agent.id] ?? .init() }
    private var hasScreen: Bool { agent.live != nil || info.screen != nil }
    private var summary: RosterChatSummary {
        RosterChatSummary(agent: agent, conversation: model.conversation(.subAgent(agent.id)), wording: wording)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            RosterInspectorHeader(title: String(localized: "About this sub-agent"), close: close)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 12) {
                        RosterTile(summary.presence, size: .l)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(agent.role.isEmpty ? agent.title : agent.role)
                                .font(.roster(size: 15, weight: 600)).frame(minHeight: 20)
                            let host = info.hostLabel ?? agent.runsOn
                            if !host.isEmpty {
                                Text(host).font(.system(size: 12))
                                    .foregroundStyle(RosterColor.ink3).frame(minHeight: 16)
                            }
                        }
                    }.padding(.horizontal, 6).padding(.top, 6)
                    if hasScreen { screen }
                    facts
                    if info.canRead != nil || info.cannotRead != nil {
                        RosterInspectorHeading(name: "Access")
                        if let can = info.canRead { access("Can read:", words: can, icon: "i-eye") }
                        if let cannot = info.cannotRead { access("Cannot read:", words: cannot, icon: "i-eyeoff") }
                    }
                    if !agent.permissions.isEmpty {
                        RosterInspectorHeading(name: "Allowed actions")
                        ForEach(agent.permissions) { permission in
                            Text([permission.action, permission.on, permission.place].filter { !$0.isEmpty }.joined(separator: " · "))
                                .rosterLineHeight(18, size: 12.5).font(.system(size: 12.5)).padding(.horizontal, 6)
                        }
                    }
                    RosterInspectorChecklist(steps: info.steps)
                    RosterInspectorFiles(files: files)
                    RosterInspectorHeading(name: "So far")
                    HStack(spacing: 5) {
                        ForEach(usage.indices, id: \.self) { i in
                            if i != 0 { Text("·").foregroundStyle(RosterColor.ink3) }
                            Text(usage[i])
                        }
                    }
                    .font(.system(size: 12.5)).monospacedDigit().frame(minHeight: 18)
                    .padding(.horizontal, 6).accessibilityElement(children: .combine)
                }.padding(.horizontal, 12).frame(maxWidth: .infinity, alignment: .leading)
            }
            RosterInspectorFooter {
                Button(AssistantWords.stop.said) { model.stop(agent.id) }
                    .disabled(!SubAgentStatusBadge(state: agent.state).canStop)
                Button(action: openScreen) {
                    HStack(spacing: 6) {
                        RosterIcon("i-monitor", size: 14)
                        Text("Open its screen")
                    }
                }.disabled(!hasScreen)
            }
        }
        .sheet(isPresented: $expanded) {
            VStack(alignment: .leading, spacing: 12) {
                RosterInspectorHeader(title: agent.title) { expanded = false }
                if case .terminal(let lines) = info.screen {
                    ScrollView([.vertical, .horizontal]) {
                        Text(lines.joined(separator: "\n")).font(.system(size: 14, design: .monospaced))
                            .foregroundStyle(RosterColor.termInk).textSelection(.enabled)
                            .padding(16)
                    }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading).background(RosterColor.term)
                } else { RosterBrowserThumbnail() }
            }
            .background(RosterColor.panel).frame(minWidth: 520, minHeight: 320)
        }
    }

    private var files: [RosterInspectorFile] {
        if !info.files.isEmpty { return info.files }
        return agent.produced.map {
            .init($0.title, kind: $0.kind, url: $0.url)
        }
    }

    private var usage: [String] {
        if !info.usage.isEmpty { return info.usage }
        let minutes = max(0, Int((agent.finished ?? wording.now).timeIntervalSince(agent.started) / 60))
        var values = ["\(minutes) min"]
        if let daily = agent.usageToday {
            if let tokens = daily.tokensToday { values.append("\(wording.tokens(tokens)) tokens today") }
            if agent.harnessSpentMicros == nil {
                let spent = daily.spentDisplay(formattedKnown: wording.money(micros: daily.spentTodayMicros, currency: daily.currency))
                values.append("\(spent.text) today")
            }
        }
        if let total = agent.harnessSpentMicros { values.append(wording.money(micros: total, currency: "$")) }
        return values
    }

    private func openScreen() {
        if let live = agent.live { model.show(live) }
        else if info.screen != nil { expanded = true }
    }

    private var screen: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button(action: openScreen) {
                Group {
                    switch info.screen {
                    case .terminal(let lines): RosterTerminalScreen(lines: lines)
                    case .web: RosterBrowserThumbnail()
                    case nil:
                        if let live = agent.live, let draw {
                            draw(live).allowsHitTesting(false)
                        } else if let live = agent.live {
                            Label(live.called, systemImage: "display").foregroundStyle(RosterColor.ink2)
                        }
                    }
                }
                .frame(maxWidth: .infinity).frame(height: 118)
                .background(RosterColor.paper, in: RoundedRectangle(cornerRadius: 9, style: .circular))
                .clipShape(RoundedRectangle(cornerRadius: 9, style: .circular)).contentShape(Rectangle())
                .rosterLandmark("panel.terminal")
            }
            .buttonStyle(.plain).padding(.horizontal, 6).padding(.top, 12).accessibilityLabel("Open its screen")
            Button(action: openScreen) {
                HStack(spacing: 6) {
                    RosterIcon("i-monitor", size: 14)
                    Text("Its screen, live").font(.system(size: 11.5))
                    Spacer(minLength: 0)
                    RosterIcon("i-max", size: 14)
                }.frame(height: 16).padding(.leading, 8).padding(.trailing, 6).padding(.top, 6)
            }.buttonStyle(.plain).foregroundStyle(RosterColor.ink3)
        }
    }

    @ViewBuilder private var facts: some View {
        let displayModel = info.modelName ?? agent.modelName
        let folder = info.folder ?? agent.folder
        if displayModel != nil || folder != nil {
            VStack(alignment: .leading, spacing: 3) {
                if let displayModel { fact("Model", displayModel) }
                if let folder { fact("Folder", folder) }
            }.padding(.horizontal, 6).padding(.top, 12)
        }
    }

    private func fact(_ title: String, _ value: String) -> some View {
        HStack(alignment: .top, spacing: 0) {
            Text(title).foregroundStyle(RosterColor.ink3).frame(width: 66, alignment: .leading)
            Text(value)
        }.font(.system(size: 12.5)).frame(minHeight: 18).accessibilityElement(children: .combine)
    }

    private func access(_ prefix: String, words: String, icon: String) -> some View {
        HStack(alignment: .top, spacing: 7) {
            RosterIcon(icon, size: 14).foregroundStyle(RosterColor.ink3)
                .frame(width: 18, alignment: .leading).padding(.top, 2)
            Text("\(Text(prefix).font(.roster(size: 12.5, weight: 500)).foregroundStyle(RosterColor.ink)) \(words)")
                .font(.system(size: 12.5)).foregroundStyle(RosterColor.ink2).rosterLineHeight(18, size: 12.5)
        }.padding(.horizontal, 6).padding(.vertical, 2)
    }
}
#endif
