import AssistantCore
import SwiftUI
#if os(iOS)
import UIKit
#endif

/// What every view of the assistant stands in: the model, and how lines are worded, which
/// follows the person's language and calendar and the minute it is.
public struct AssistantRoot<Content: View>: View {
    private let model: AssistantModel
    private let engine: AnyView?
    private let content: Content
    @Environment(\.locale) private var locale
    @Environment(\.calendar) private var calendar
    @Environment(\.colorScheme) private var system
    @Environment(\.accessibilityReduceMotion) private var reduced

    /// `engine` is a view the source needs to stand in the window to do its work, though it
    /// shows nothing: on an iPhone a web view runs its page only while it is in a window. It is
    /// given no room and is out of sight and out of VoiceOver's way.
    public init(model: AssistantModel, engine: AnyView? = nil, @ViewBuilder content: () -> Content) {
        self.model = model
        self.engine = engine
        self.content = content()
    }

    /// Light or dark, as every part of the frame is drawn: the look the person's Tilo has, so
    /// that frame and Tilo never differ, and the system's until their Tilo has said one.
    private var look: ColorScheme {
        switch model.look {
        case .dark?: .dark
        case .light?: .light
        case nil: system
        }
    }

    public var body: some View {
        TimelineView(.everyMinute) { moment in
            content.environment(\.wording, Wording(locale: locale, calendar: calendar, now: moment.date))
        }
        // The frame's own parts take the look of the person's Tilo, and follow it as it changes.
        // The engine's view below does not: Tilo's page reads the system's look from the view
        // it stands in, and a theme that follows the system must never read the frame's back.
        .environment(\.colorScheme, look)
        .animation(reduced ? nil : .easeOut(duration: Motion.fast), value: look)
        .background {
            if let engine {
                engine.frame(width: 0, height: 0).opacity(0).allowsHitTesting(false).accessibilityHidden(true)
            }
        }
        .environment(model)
        .font(.body14)
        .drawingLines()
        .foregroundStyle(Token.ink)
    }
}

public enum WaitingTarget: Equatable, Sendable { case item(Item.ID, Chat), subAgent(SubAgent.ID) }

extension AssistantModel {
    public func firstWaitingTarget(preferring lines: [SinceLeft.Line] = []) -> WaitingTarget? {
        if let item = lines.first(where: { $0.state == .waiting && $0.item != nil })?.item ?? tasks(.needsInput).first(where: { $0.item != nil })?.item
            ?? tasks(.readyForReview).first(where: { $0.item != nil })?.item ?? sinceLeft?.waits.first(where: { $0.state == .waiting && $0.item != nil })?.item
            ?? conversation(.main).items.first(where: { $0.waits })?.id { return .item(item, .main) }
        if let a = subAgents.first(where: { $0.state == .needsYou }) { let sub = Chat.subAgent(a.id); return conversation(sub).items.first(where: { $0.waits }).map { .item($0.id, sub) } ?? .subAgent(a.id) }
        return nil
    }
    @discardableResult public func openFirstWaiting(preferring lines: [SinceLeft.Line] = []) -> Bool {
        putAwayStage(); guard let target = firstWaitingTarget(preferring: lines) else { showTasks(.active); return false }
        showsPanel = false; switch target { case .item(let i, let c): show(i, in: c); case .subAgent(let id): open(.subAgent(id)) }; return true
    }
}

private let phoneEdge: CGFloat = 16; let phoneSheetGrabber: CGFloat = 22
private func orderedLiveTabs(staged: LiveThing?, opened: [LiveThing], live: [LiveThing], reverseOpened: Bool = false) -> [LiveThing] {
    var newest: [String: LiveThing] = [:], seen: Set<String> = []
    for t in live where newest[t.mountKey] == nil { newest[t.mountKey] = t }
    return ([staged].compactMap({ $0 }) + (reverseOpened ? Array(opened.reversed()) : opened) + live).compactMap { seen.insert($0.mountKey).inserted ? (newest[$0.mountKey] ?? $0) : nil }
}

/// A button of the window's top bar: `.tb`, and `.tb.on`.
struct BarButton: View {
    let sign: Sign
    var isOn = false
    let label: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Glyph(sign).foregroundStyle(isOn ? Token.ink : Token.ink2)
                .frame(width: Measure.toolbarButton, height: Measure.toolbarButton)
                .background(isOn ? Token.raised : Token.clear, in: RoundedRectangle(cornerRadius: 8))
                .contentShape(RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .tip(label)
    }
}

/// Asks for a new sub-agent's job. Just the job: the main agent picks its role and its model.
struct JobSheet: View {
    @Environment(AssistantModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var job = ""
    @FocusState private var writes: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(AssistantWords.newSubAgent.said).font(.title15).foregroundStyle(Token.ink)
                .accessibilityAddTraits(.isHeader)
            TextField(AssistantWords.subAgentJob.said, text: $job, axis: .vertical)
                .lineLimit(3...8)
                .textFieldStyle(.plain)
                .font(.field15)
                .focused($writes)
                .padding(12)
                .background(Token.content, in: RoundedRectangle(cornerRadius: 10))
                .overlay { RoundedRectangle(cornerRadius: 10).strokeBorder(Token.line, lineWidth: 1) }
            Fine(words: AssistantWords.subAgentJobBody.said)
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Button(AssistantWords.cancel.said) { dismiss() }
                    .buttonStyle(BoxButtonStyle()).keyboardShortcut(.cancelAction)
                Button(AssistantWords.start.said) {
                    model.startSubAgent(job: job)
                    dismiss()
                }
                .buttonStyle(BoxButtonStyle(isMain: true))
                .keyboardShortcut(.defaultAction)
                .disabled(job.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(20)
        .frame(minWidth: 320, idealWidth: 460)
        .background(Token.raised)
        .onAppear { writes = true }
    }
}

/// What is said over the message field of whether Tilo answers. After a try that failed: that
/// Tilo cannot be reached, and the one press that asks again. From the app's opening until the
/// main chat stands: the quiet word for waiting, one sentence through every step behind it (the
/// page, the session, the look for the assistant, what answers for it), so that a server that
/// takes its time is not silent and no step is said as if it were something new. A try that is
/// in work is never said to have failed, however long it takes. Where Tilo answers and does not
/// let this device in, that is said in its place, with the way in offered (`WayInOffer`).
public struct ReachLine: View {
    @Environment(AssistantModel.self) private var model

    public init() {}

    public var body: some View {
        if model.joinStops {
            WayInOffer()
        } else if model.reach == .unreachable {
            // What says it carries the way on with it: the press is where the sentence is, not
            // hunted for in the menu bar or at the way in.
            HStack(spacing: 10) {
                Text(AssistantWords.notReachable.said).font(.small12).foregroundStyle(Token.ink2)
                    .fixedSize(horizontal: false, vertical: true)
                Button(AssistantWords.tryAgain.said) { model.tryAgain(whereItStopped: model.joinApproved != nil) }
                    .buttonStyle(PillStyle(isMain: true))
            }
            .padding(.leading, 12).padding(.trailing, 5).padding(.vertical, 5)
            .background(Token.raised, in: Capsule())
            .padding(.horizontal, 16).padding(.bottom, 6)
            .accessibilityElement(children: .contain)
        } else if model.isStarting {
            Fine(words: AssistantWords.pairing.said).padding(.bottom, 6)
        }
    }
}

/// Where the person's Tilo answers and does not let this device in: one sentence that says so
/// and what its button does, and the button, which does what "Sign out of this device" does
/// and so shows the way in. Nothing happens until the person presses.
struct WayInOffer: View {
    @Environment(AssistantModel.self) private var model

    var body: some View {
        VStack(spacing: 8) {
            Text(AssistantWords.joinStops.said).font(.small12).foregroundStyle(Token.ink2)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            Button(AssistantWords.signOutToPair.said) { model.signOut() }.buttonStyle(BoxButtonStyle(isMain: true))
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(Token.raised, in: RoundedRectangle(cornerRadius: 12))
        .padding(.horizontal, 16).padding(.bottom, 6)
    }
}

struct SubAgentStatusPill: View {
    let badge: SubAgentStatusBadge; var isWriting = false
    var body: some View {
        let (dot, ink, fill): (Token, Token, Token) = switch badge.state { case .working: (.asst, .asst, .asstTint); case .needsYou, .failed: (.you, .you, .youTint); case .done: (.on, .on, .onTint); case .stopped: (.ink3, .ink2, .raised) }
        HStack(spacing: 5) {
            if isWriting && badge.state == .working { WritingDots(writes: true, dot: 2.0, pitch: 3.0, lift: 1.8).frame(width: 9, height: 8) } else { Circle().fill(dot).frame(width: 6, height: 6) }
            Text(badge.label).font(.tilo(11.5, .semibold)).foregroundStyle(ink).lineLimit(1)
        }.padding(.horizontal, 8).padding(.vertical, 3).background(fill, in: Capsule()).fixedSize(horizontal: true, vertical: false).accessibilityElement(children: .ignore).accessibilityLabel(badge.label)
    }
}

struct SubAgentMetaPill: View {
    let label: String; var tipText: String?
    var body: some View {
        let p = Text(label).font(.tilo(11.5, .medium)).foregroundStyle(Token.ink2).lineLimit(1).padding(.horizontal, 7).padding(.vertical, 2.5).capsuleGround(Token.raised, edge: Token.line).fixedSize(horizontal: true, vertical: false).accessibilityLabel(label)
        if let tipText, !tipText.isEmpty { p.tip(tipText) } else { p }
    }
}

struct SubAgentStopButton: View {
    let agent: SubAgent; let action: () -> Void
    var body: some View {
        let tip = "\(AssistantWords.stop.said) \(agent.title)"
        Button(action: action) {
            HStack(spacing: 5) { Glyph(.stop, side: 11, grows: false); Text(AssistantWords.stop.said).font(.tilo(12, .semibold)).lineLimit(1) }
                .foregroundStyle(Token.you).padding(.horizontal, 10).padding(.vertical, 5).background(Token.youTint, in: Capsule()).contentShape(Capsule()).fixedSize(horizontal: true, vertical: false)
        }.buttonStyle(.plain).accessibilityLabel(AssistantWords.stop.said).accessibilityHint(tip).tip(tip)
    }
}

struct SubAgentHeaderBar: View {
    let agent: SubAgent; var showsBackToMain = false; var showsStop = true; var showsChrome = false
    @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording; @Environment(\.dynamicTypeSize) private var textSize
    var body: some View {
        if showsChrome { VStack(spacing: 0) { headerContent.frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, phoneEdge).padding(.vertical, 8).background(Token.content); Hairline() } }
        else { headerContent }
    }
    private var headerContent: some View {
        let badge = SubAgentStatusBadge(state: agent.state), location = SubAgentLocation.of(agent)
        let meta = textSize.isAccessibilitySize ? AnyLayout(Flow(spacing: 6, lineSpacing: 4)) : AnyLayout(HStackLayout(spacing: 6))
        return VStack(alignment: .leading, spacing: showsBackToMain ? 6 : 3) {
            if showsBackToMain {
                HStack(spacing: 8) {
                    Button { model.open(.main) } label: {
                        HStack(spacing: 4) { Glyph(.back, side: 12, grows: false); Text(AssistantWords.backToMain.said).font(.tilo(12.5, .medium)).lineLimit(1) }
                            .foregroundStyle(Token.asst).padding(.horizontal, 8).padding(.vertical, 4).background(Token.asstTint, in: Capsule()).contentShape(Capsule())
                    }.buttonStyle(.plain).accessibilityLabel(AssistantWords.backToMain.said)
                    Spacer(minLength: 8); if showsStop && badge.canStop { SubAgentStopButton(agent: agent) { model.stop(agent.id) } }
                }
            }
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 7) {
                        Text(agent.title).font(.title15).foregroundStyle(Token.ink).lineLimit(textSize.isAccessibilitySize ? 2 : 1)
                            .accessibilityLabel("\(agent.title), \(wording.header(agent).spoken)").accessibilityAddTraits(.isHeader)
                        SubAgentStatusPill(badge: badge, isWriting: model.isWriting(.subAgent(agent.id)))
                    }
                    meta { if !agent.role.isEmpty { SubAgentMetaPill(label: agent.role) }; SubAgentMetaPill(label: location.label, tipText: agent.runsOn) }
                }
                if !showsBackToMain && showsStop && badge.canStop { Spacer(minLength: 6); SubAgentStopButton(agent: agent) { model.stop(agent.id) } }
            }
        }
    }
}

struct SubAgentSteeringBar: View {
    let chat: Chat; @Environment(AssistantModel.self) private var model
    var body: some View {
        if case .subAgent(let id) = chat, let agent = model.subAgent(id), let guidance = model.steeringGuidance(for: chat) {
            let needs = agent.state == .needsYou, hasDraft = !(model.drafts[chat]?.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true), shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
            Button { model.focusComposer() } label: {
                HStack(spacing: 8) {
                    if model.isWriting(chat) && !needs { WritingDots(writes: true, dot: 2.0, pitch: 3.0, lift: 1.8).frame(width: 9, height: 8) } else { Circle().fill(needs ? Token.you : Token.asst).frame(width: 6, height: 6) }
                    Text(guidance).font(.small12).foregroundStyle(Token.ink2).lineLimit(2).multilineTextAlignment(.leading); Spacer(minLength: 4)
                    if hasDraft && !needs { Text(AssistantWords.sendsMidFlight.said).font(.tilo(11, .semibold)).foregroundStyle(Token.asst).lineLimit(1) }
                }.padding(.horizontal, 12).padding(.vertical, 7).background(needs ? Token.youTint : Token.asstTint, in: shape).contentShape(shape)
            }
            .buttonStyle(.plain).accessibilityLabel(hasDraft && !needs ? "\(guidance), \(AssistantWords.sendsMidFlight.said)" : guidance)
            .frame(maxWidth: Measure.column).padding(.horizontal, Measure.rowGutter).padding(.bottom, 6).frame(maxWidth: .infinity)
        }
    }
}

#if os(macOS)
/// The Mac's window: the sidebar, the conversation with its field, and the Tasks panel, as drawn.
public struct MacWindow: View {
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording
    /// Which task's detail stands open over the window: every view under it opens one by naming it.
    @State private var opened = OpenedTask()

    public init() {}

    public var body: some View {
        @Bindable var model = model
        @Bindable var opened = opened
        Group {
            switch model.session {
            case .none:
                Rectangle().fill(Token.content)
            case .signedOut, .reset, .asked, .pairing, .confirming:
                WayIn()
            case .signedIn:
                if model.showsSetupFunnel && !(model.place == .assistantView && model.setup == .ready) {
                    SetupFunnelView(topInset: 24)
                } else {
                    frame
                }
            }
        }
        .background(Token.content)
        .ignoresSafeArea()
        .sheet(isPresented: $model.asksForJob) { JobSheet() }
        .sheet(item: $model.selecting) { SelectTextSheet(words: $0) }
        .sheet(isPresented: $model.showsIMessageSetup) { IMessageSetupSheet() }
        .sheet(item: $model.iMessageClaim) { IMessageClaimSheet(claim: $0) }
        .sheet(isPresented: $opened.isShown) { OpenedTaskSheet() }
        .environment(opened)
    }

    private var frame: some View {
        HStack(spacing: 0) {
            if model.showsSidebar {
                Sidebar()
                    // Room for the window's three buttons, where the drawing has its three dots.
                    .padding(.top, 27)
                    .frame(width: Measure.sidebar)
                Rectangle().fill(Token.line).frame(width: 1)
            }
            VStack(spacing: 0) {
                topBar
                if case .chat(.subAgent(let id)) = model.place, model.subAgent(id) != nil {
                    Rectangle().fill(Token.line).frame(height: 1)
                }
                switch model.place {
                case .chat(let chat):
                    ConversationView(chat: chat)
                    ReachLine()
                    SubAgentSteeringBar(chat: chat)
                    Composer(chat: chat).layoutPriority(1)
                case .assistantView:
                    SupervisionView(standsInTheWindow: true)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // The assistant view is a card on the page's ground, as the drawing has it.
            .background(model.place == .assistantView ? Token.page : Token.content)
            // The middle of the window is read as one part, between the sidebar and the Tasks panel.
            .accessibilityElement(children: .contain)
            .accessibilityLabel((model.place == .assistantView ? AssistantWords.assistantView : AssistantWords.conversation).said)
            if let staged = model.stagedLive, case .chat(let chat) = model.place {
                Rectangle().fill(Token.line).frame(width: 1)
                SplitStudioStage(staged: staged, chat: chat)
                    .frame(minWidth: 480, maxWidth: .infinity, maxHeight: .infinity)
            } else if model.showsPanel, model.chat != nil {
                Rectangle().fill(Token.line).frame(width: 1)
                TasksPanel {
                    if model.cancelFieldStepping?() == true { return }
                    model.showsPanel = false
                }
                    .frame(width: Measure.panel)
            }
        }
    }

    private var topBar: some View {
        let currentSubAgent: SubAgent? = if case .chat(.subAgent(let id)) = model.place { model.subAgent(id) } else { nil }
        let activeList = model.prioritizedActiveSubAgents
        return HStack(spacing: 6) {
            if !model.showsSidebar { BarButton(sign: .side, label: AssistantWords.showSidebar.said) { model.showsSidebar = true } }
            if let agent = currentSubAgent { SubAgentHeaderBar(agent: agent, showsBackToMain: false, showsStop: false) }
            Spacer(minLength: 8)
            if let agent = currentSubAgent, SubAgentStatusBadge(state: agent.state).canStop { SubAgentStopButton(agent: agent) { model.stop(agent.id) } }
            WorkingTasksPill()
            if let target = model.nextActiveSubAgent(after: currentSubAgent?.id) {
                let said = activeList.count == 1 ? target.title : AssistantWords.subAgentsCount.said(["count": String(activeList.count)])
                Button { model.open(.subAgent(target.id)) } label: {
                    HugOrFill(most: 240) {
                        LivePill(words: said, tone: model.subAgentsNeedingYou > 0 ? .needsYou : .working, moves: activeList.contains { model.isWriting(.subAgent($0.id)) })
                    }.accessibilityElement(children: .ignore).accessibilityLabel(activeList.count == 1 ? "\(target.title), \(AssistantWords.showSubAgent.said)" : said)
                }.buttonStyle(PillPress())
            }
            if model.chat != nil {
                BarButton(sign: .panel, isOn: model.showsPanel, label: (model.showsPanel ? AssistantWords.hideTasks : AssistantWords.showTasks).said) {
                    model.putAwayStage(); model.showsPanel.toggle()
                }
                .overlay(alignment: .topTrailing) { if !model.showsPanel, model.waiting > 0 { CountBadge(count: model.waiting).offset(x: 3, y: -3).allowsHitTesting(false) } }
                .accessibilityValue(!model.showsPanel && model.waiting > 0 ? AssistantWords.waitingCount.said(["count": String(model.waiting)]) : "")
            }
            if model.stagedLive == nil, !model.showsPanel, let chat = model.chat, !model.openLiveTabs(in: chat).isEmpty || !model.liveThings(in: chat).isEmpty {
                BarButton(sign: .plus, label: AssistantWords.openLiveView.said) { model.showNextLive(in: chat) }.keyboardShortcut("j", modifiers: [.command, .option])
            }
            BarButton(sign: .new, label: AssistantWords.newSubAgent.said) { model.asksForJob = true }
        }.padding(.horizontal, 14).padding(.vertical, 10).frame(minHeight: 48).padding(.leading, model.showsSidebar ? 0 : 64)
    }
}

struct SplitStudioStage: View {
    let staged: LiveThing; let chat: Chat
    @Environment(AssistantModel.self) private var model; @Environment(\.liveStageView) private var drawStage
    @Environment(\.liveStageGroupView) private var drawStageGroup; @Environment(\.liveThingView) private var drawInline

    var body: some View {
        let panes = model.stagePanes
        VStack(spacing: 0) {
            tabBar(panes: panes); Hairline()
            if panes.count > 1 { splitPaneHeaders(panes); Hairline() }
            stageContent(panes: panes).frame(maxWidth: .infinity, maxHeight: .infinity)
        }.background(Token.content)
    }

    private func tabBar(panes: [LiveThing]) -> some View {
        let activeKeys = Set(panes.map(\.mountKey)), canSplit = panes.count < AssistantModel.maxStagePanes
        return HStack(spacing: 6) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) { ForEach(tabs, id: \.mountKey) { tabItem($0, activeKeys: activeKeys, paneCount: panes.count, canSplit: canSplit) } }
            }
            Menu {
                let shared = model.liveThings(in: chat)
                if shared.isEmpty { Text(AssistantWords.noLiveViews.said) }
                ForEach(shared, id: \.mountKey) { item in Button(item.called) { model.show(item) } }
            } label: {
                Glyph(.plus, side: 13, grows: false).foregroundStyle(Token.ink2).frame(width: 28, height: 28).background(Token.content, in: RoundedRectangle(cornerRadius: 7))
            }.menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().accessibilityLabel(AssistantWords.openLiveView.said).tip(AssistantWords.openLiveView.said)
            Button { if model.cancelFieldStepping?() != true { model.putAwayStage() } } label: {
                Text("×").font(.tilo(16, .medium)).foregroundStyle(Token.ink2).frame(width: 28, height: 28).background(Token.content, in: RoundedRectangle(cornerRadius: 7))
            }.buttonStyle(.plain).keyboardShortcut(.cancelAction).accessibilityLabel(AssistantWords.closeStage.said).tip(AssistantWords.closeStage.said)
        }.padding(.horizontal, 12).padding(.vertical, 8).background(Token.raised)
    }

    private func tabItem(_ item: LiveThing, activeKeys: Set<String>, paneCount: Int, canSplit: Bool) -> some View {
        let selected = item.mountKey == staged.mountKey, inSplit = activeKeys.contains(item.mountKey)
        return HStack(spacing: 4) {
            Button { model.show(item) } label: {
                HStack(spacing: 5) {
                    if inSplit && paneCount > 1 { Circle().fill(Token.asst).frame(width: 6, height: 6) }
                    Text(item.called).font(.tilo(12, inSplit ? .semibold : .medium)).foregroundStyle(inSplit ? Token.ink : Token.ink2).lineLimit(1)
                }.padding(.leading, 10).padding(.trailing, (!inSplit && canSplit) ? 4 : 10).padding(.vertical, 5)
            }.buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
            if !inSplit && canSplit {
                Button { model.splitIntoStage(item) } label: { Glyph(.side, side: 12, grows: false).foregroundStyle(Token.ink3).padding(.trailing, 7).padding(.vertical, 5) }
                    .buttonStyle(.plain).accessibilityLabel(AssistantWords.openSideBySideNamed.said(["name": item.called])).tip(AssistantWords.openSideBySide.said)
            }
        }
        .background(inSplit ? Token.content : Token.clear, in: RoundedRectangle(cornerRadius: 7))
        .overlay { RoundedRectangle(cornerRadius: 7).strokeBorder(inSplit ? Token.asst : Token.line, lineWidth: selected ? 1.25 : 1) }
        .contextMenu {
            if !inSplit && canSplit { Button(AssistantWords.openSideBySide.said) { model.splitIntoStage(item) } }
            Button(AssistantWords.closeStage.said) { model.closeLiveTab(LiveThing.ID(item.mountKey)) }
        }
    }

    private func splitPaneHeaders(_ panes: [LiveThing]) -> some View {
        HStack(spacing: 0) {
            ForEach(Array(panes.enumerated()), id: \.element.mountKey) { index, pane in
                HStack(spacing: 6) {
                    Text(pane.called).font(.tilo(11.5, .medium)).foregroundStyle(Token.ink2).lineLimit(1); Spacer(minLength: 4)
                    Button { model.closeStagePane(pane.mountKey) } label: { Glyph(.x, side: 11).foregroundStyle(Token.ink3).frame(width: 20, height: 20).contentShape(Rectangle()) }
                        .buttonStyle(.plain).accessibilityLabel(AssistantWords.closeSplitNamed.said(["name": pane.called])).tip(AssistantWords.closeSplit.said)
                }.padding(.horizontal, 10).padding(.vertical, 4).frame(maxWidth: .infinity)
                if index + 1 < panes.count { Rectangle().fill(Token.line).frame(width: 1) }
            }
        }.fixedSize(horizontal: false, vertical: true).background(Token.raised)
    }

    @ViewBuilder private func stageContent(panes: [LiveThing]) -> some View {
        if panes.count > 1 {
            if let drawGroup = drawStageGroup { drawGroup(panes) }
            else if let draw = drawStage ?? drawInline { HStack(spacing: 1) { ForEach(panes, id: \.mountKey) { draw($0).id($0.mountKey) } } }
            else { HStack(spacing: 1) { ForEach(panes, id: \.mountKey) { panePlaceholder($0, markSide: 24) } } }
        } else if let draw = drawStage ?? drawInline { draw(staged).id(staged.mountKey) }
        else { panePlaceholder(staged, markSide: 28) }
    }

    private func panePlaceholder(_ thing: LiveThing, markSide: CGFloat) -> some View {
        VStack(spacing: 8) { Mark(side: markSide); Text(thing.called).font(.title15).foregroundStyle(Token.ink) }.frame(maxWidth: .infinity, maxHeight: .infinity)
    }
    private var tabs: [LiveThing] { Self.tabs(staged: staged, opened: model.openLiveTabs(in: chat), live: model.liveThings(in: chat)) }
    static func tabs(staged: LiveThing?, opened: [LiveThing], live: [LiveThing]) -> [LiveThing] { orderedLiveTabs(staged: staged, opened: opened, live: live) }
}
#endif

#if os(iOS)
private extension View {
    /// The ground a whole screen of the iPhone stands on. It reaches past every safe area, the
    /// keyboard's too: the keyboard's upper corners are round, and what they leave in sight is
    /// the screen's own ground, where the system's view under it is black in the dark.
    func ground(_ token: Token) -> some View {
        background { Rectangle().fill(token).ignoresSafeArea() }
    }
}

/// The iPhone's order of the same views: the conversation first, the sidebar one step
/// back, the Tasks panel as a sheet over the conversation.
public struct PhoneRoot: View {
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording
    @State private var path: [AssistantModel.Place]
    /// Which task's detail stands open: every view under the root opens one by naming it.
    @State private var opened = OpenedTask()
    /// Whether the app is in front. When it leaves the front the system keeps a picture of its
    /// window, and what stands in a protected field is put out of sight before that. An app that
    /// is brought up while it is not in front begins covered.
    @State private var inFront = UIApplication.shared.applicationState == .active
    @Environment(\.dynamicTypeSize) private var textSize

    /// `path` is what stands on the list of conversations when the window opens: the main chat,
    /// unless something else is asked for. Empty is the list itself.
    public init(path: [AssistantModel.Place] = [.chat(.main)]) {
        _path = State(initialValue: path)
    }

    public var body: some View {
        @Bindable var model = model
        sessionContent
            .sheet(isPresented: $model.asksForJob) {
                JobSheet().presentationDetents([.medium])
            }
            // A task's own sheet over the chat. While the Tasks sheet is up it stands over that one
            // instead: a view shows one sheet at a time.
            .sheet(isPresented: Binding(get: { !model.showsPanel && opened.isShown }, set: { opened.isShown = $0 })) {
                OpenedTaskSheet()
            }
            .sheet(item: $model.selecting) {
                SelectTextSheet(words: $0).presentationDetents([.medium, .large]).presentationDragIndicator(.visible)
            }
            .sheet(item: $model.stagedLive) { thing in
                PhoneLiveStageSheet(thing: thing)
                    .presentationDetents([.large])
                    .presentationDragIndicator(.visible)
            }
            .sheet(isPresented: $model.showsIMessageSetup) {
                IMessageSetupSheet()
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
            }
            .sheet(item: $model.iMessageClaim) { claim in
                IMessageClaimSheet(claim: claim)
                    .presentationDetents([.medium])
                    .presentationDragIndicator(.visible)
            }
            .environment(\.coversSecrets, !inFront)
            // An iPhone's Settings show the version alone, so the app says its build itself: at
            // its way in and in its list, in the words of the Mac's About window.
            .environment(\.buildSaid, AssistantBuild.said(info: Bundle.main.infoDictionary))
            // Every word the system has for leaving the front covers, whichever comes first; only being
            // in front again uncovers.
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in inFront = false }
            .onReceive(NotificationCenter.default.publisher(for: UIScene.willDeactivateNotification)) { _ in inFront = false }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)) { _ in inFront = false }
            .onReceive(NotificationCenter.default.publisher(for: UIScene.didEnterBackgroundNotification)) { _ in inFront = false }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in inFront = true }
            .environment(opened)
    }

    private var sessionContent: some View {
        @Bindable var model = model
        @Bindable var opened = opened
        return Group {
            switch model.session {
            case .none:
                Rectangle().fill(Token.content).ignoresSafeArea()
            case .signedOut, .reset, .asked, .pairing, .confirming:
                WayIn()
            case .signedIn:
                if model.showsSetupFunnel {
                    SetupFunnelView()
                        .ground(Token.content)
                        .scrollDismissesKeyboard(.interactively)
                } else {
                    NavigationStack(path: $path) {
                        Sidebar { path = [model.place] }
                            .ground(Token.content)
                            .toolbar(.hidden, for: .navigationBar)
                            .navigationDestination(for: AssistantModel.Place.self) { screen($0) }
                    }
                    .tint(Token.ink)
                    // While a live view fills the screen, its sheet is what the back gesture puts away:
                    // the chat under it stays the one the person was in.
                    .onChange(of: model.place) {
                        if model.stagedLive == nil, path.last != model.place { path = [model.place] }
                    }
                    .sheet(isPresented: $model.showsPanel) {
                        TasksPanel { model.showsPanel = false }
                            // Its own head stands under the grabber, as the stage's does.
                            .padding(.top, phoneSheetGrabber)
                            .background(Token.content)
                            .sheet(isPresented: $opened.isShown) { OpenedTaskSheet() }
                            .presentationDetents([.medium, .large])
                            .presentationDragIndicator(.visible)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func screen(_ place: AssistantModel.Place) -> some View {
        VStack(spacing: 0) {
            switch place {
            case .chat(let chat):
                if case .subAgent(let id) = chat, let agent = model.subAgent(id) {
                    SubAgentHeaderBar(agent: agent, showsBackToMain: true, showsStop: true, showsChrome: true)
                }
                // The strip and the conversation are one stretch: the strip's own hairline closes it,
                // and the conversation's end fades over nothing but the pieces that scroll under it.
                PhoneNowStrip(chat: chat)
                let nothingUnder = model.liveThings(in: chat).isEmpty && model.activeSubAgents.isEmpty && model.waiting == 0
                    && !model.tasks.contains(where: \.isActivelyWorking)
                ConversationView(chat: chat, head: nil, footFade: nothingUnder)
                    // A touch on the conversation puts the keyboard away. What is touched still takes the touch.
                    .simultaneousGesture(TapGesture().onEnded { Self.putKeyboardAway() })
                ReachLine()
                SubAgentSteeringBar(chat: chat)
                Composer(chat: chat).layoutPriority(1)
            case .assistantView:
                SupervisionView()
            }
        }
        .ground(place == .assistantView ? Token.page : Token.content)
        // A drag down the conversation takes the keyboard down with the finger, as the system's own apps do.
        .scrollDismissesKeyboard(.interactively)
        .navigationTitle(title(place))
        .navigationBarTitleDisplayMode(.inline)
        // The bar stands on the window's own ground: the conversation does not show through its title.
        .toolbarBackground(place == .assistantView ? Token.page : Token.content, for: .navigationBar)
        .toolbarBackgroundVisibility(.visible, for: .navigationBar)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                if case .chat = place {
                    Button {
                        model.showsPanel = true
                    } label: {
                        Glyph(.panel, side: 20, grows: false)
                    }
                    .accessibilityLabel(AssistantWords.showTasks.said)
                }
                Button {
                    model.asksForJob = true
                } label: {
                    Glyph(.new, side: 20, grows: false)
                }
                .accessibilityLabel(AssistantWords.newSubAgent.said)
            }
        }
    }

    /// Whoever holds the keyboard lets it go. The field keeps its words, and sending does not call
    /// this: after a message the field is empty and takes the next one.
    private static func putKeyboardAway() {
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }

    private func title(_ place: AssistantModel.Place) -> String {
        switch place {
        case .chat(.main): AssistantWords.mainChat.said
        case .chat(.subAgent(let id)): model.subAgent(id)?.title ?? AssistantWords.subAgents.said
        case .assistantView: AssistantWords.assistantView.said
        }
    }
}

private struct PhoneNowStrip: View {
    let chat: Chat; @Environment(AssistantModel.self) private var model

    var body: some View {
        let plan = model.subAgentStripPlan(in: chat), staged = model.stagedLive.flatMap { $0.chat == chat ? $0 : nil }
        let lives = Self.tabs(staged: staged, opened: model.openLiveTabs(in: chat), live: model.liveThings(in: chat))
        let works = model.tasks.contains(where: \.isActivelyWorking)
        if !plan.isEmpty || model.waiting > 0 || !lives.isEmpty || works {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    if model.waiting > 0 {
                        let label = AssistantWords.waitingCount.said(["count": String(model.waiting)])
                        Button { model.openFirstWaiting() } label: {
                            HStack(spacing: 6) { Circle().fill(Token.you).frame(width: 6, height: 6); Text(label).font(.tilo(12, .semibold)).foregroundStyle(Token.ink) }
                                .padding(.horizontal, 11).padding(.vertical, 8).background(Token.youTint, in: Capsule())
                        }.buttonStyle(.plain).accessibilityLabel(label).accessibilityHint(model.firstWaitingTarget() != nil ? AssistantWords.waitsForAnswer.said : AssistantWords.showTasks.said)
                    }
                    if works { WorkingTasksPill(roomy: true) }
                    if let g = plan.groupPill {
                        let needs = g.needsYouCount > 0
                        Button { model.open(.subAgent(g.target)) } label: {
                            HStack(spacing: 6) {
                                Circle().fill(needs ? Token.you : Token.asst).frame(width: 6, height: 6)
                                Text(g.label).font(.tilo(12, .semibold)).foregroundStyle(Token.ink).lineLimit(1)
                                if let detail = g.detailLabel { Text(detail).font(.tilo(11, .semibold)).foregroundStyle(Token.you).lineLimit(1) }
                            }.padding(.horizontal, 11).padding(.vertical, 8).capsuleGround(needs ? Token.youTint : Token.raised, edge: needs ? Token.you : Token.line)
                        }.buttonStyle(.plain).accessibilityLabel(g.accessibilityLabel)
                    }
                    ForEach(plan.entries) { e in
                        let needs = e.badge.needsAttention
                        Button { model.open(.subAgent(e.agent.id)) } label: {
                            HStack(spacing: 6) {
                                if e.isWriting && !needs { WritingDots(writes: true, dot: 2.0, pitch: 3.0, lift: 1.8).frame(width: 9, height: 8) }
                                else { Circle().fill(needs ? Token.you : Token.asst).frame(width: 6, height: 6) }
                                Text(e.agent.title).font(.tilo(12, e.isSelected || needs ? .semibold : .medium)).foregroundStyle(Token.ink).lineLimit(1)
                                if needs { Text(e.badge.label).font(.tilo(11, .semibold)).foregroundStyle(Token.you).lineLimit(1) }
                            }.padding(.horizontal, 11).padding(.vertical, 8).background(needs ? Token.youTint : Token.asstTint, in: Capsule())
                                .overlay { if e.isSelected { Capsule().strokeBorder(needs ? Token.you : Token.asst, lineWidth: 1.2) } }
                        }.buttonStyle(.plain).accessibilityLabel(e.accessibilityLabel).accessibilityAddTraits(e.isSelected ? .isSelected : [])
                    }
                    ForEach(lives, id: \.mountKey) { t in
                        let shown = t.mountKey == staged?.mountKey
                        Button { model.show(t) } label: {
                            HStack(spacing: 6) { Circle().fill(shown ? Token.asst : Token.ink3).frame(width: 6, height: 6); Text("\(t.called) ⤢").font(.tilo(12, .medium)).foregroundStyle(Token.ink).lineLimit(1) }
                                .padding(.horizontal, 11).padding(.vertical, 8).capsuleGround(Token.raised, edge: shown ? Token.asst : Token.line)
                        }.buttonStyle(.plain).accessibilityLabel(AssistantWords.openFullScreenNamed.said(["name": t.called])).accessibilityAddTraits(shown ? .isSelected : [])
                    }
                }.padding(.horizontal, phoneEdge).padding(.vertical, 8)
            }.background(Token.content)
            Hairline()
        }
    }
    static func tabs(staged: LiveThing?, opened: [LiveThing], live: [LiveThing]) -> [LiveThing] { orderedLiveTabs(staged: staged, opened: opened, live: live, reverseOpened: true) }
}

private struct PhoneLiveStageSheet: View {
    let thing: LiveThing; @Environment(AssistantModel.self) private var model
    @Environment(\.liveStageView) private var drawStage; @Environment(\.liveThingView) private var drawInline
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Button { model.stagedLive = nil } label: {
                    HStack(spacing: 3) { Glyph(.back, side: 15, grows: false); Text(AssistantWords.back.said).font(.tilo(15, .medium)) }
                        .foregroundStyle(Token.asst).frame(minHeight: 34).contentShape(Rectangle())
                }.buttonStyle(.plain).keyboardShortcut(.cancelAction).accessibilityLabel(AssistantWords.back.said)
                Text(thing.called).font(.title15).foregroundStyle(Token.ink).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
            }.padding(.horizontal, phoneEdge).padding(.top, phoneSheetGrabber).padding(.bottom, 10).background(Token.content)
            Hairline()
            if let draw = drawStage ?? drawInline { draw(thing).id(thing.mountKey).frame(maxWidth: .infinity, maxHeight: .infinity) }
        }.background(Token.content).presentationBackground(Token.content)
    }
}
#endif
