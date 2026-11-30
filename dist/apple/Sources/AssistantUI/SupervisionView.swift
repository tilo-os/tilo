import AssistantCore
import SwiftUI

public struct SupervisionView: View {
    @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording; @Environment(\.dynamicTypeSize) private var textSize
    @State private var detail: Detail?
    enum Detail: String, Identifiable { case howIWork, connections, thisMac, logins, importance, learned, mutedOffers, places, workspaces; var id: String { rawValue } }
    private let standsInTheWindow: Bool
    public init(standsInTheWindow: Bool = false) { self.standsInTheWindow = standsInTheWindow }

    public var body: some View {
        let facts = model.supervision
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                if standsInTheWindow { reading }
                if let problem = model.problem, !problem.isEmpty { SetupInlineProblem(problem: problem) }
                status(facts); day(facts.day); reach(facts); knows(facts); works(facts)
            }
            .frame(maxWidth: 760).padding(.horizontal, Measure.rowGutter).padding(.top, 4).padding(.bottom, 32).frame(maxWidth: .infinity)
        }
        .background(Token.page).onAppear { model.loadModels(); model.refreshMacContextStatus() }.pollMacAnalysis(model)
        .sheet(item: $detail) { if $0 == .howIWork { ScheduleEditor() } else { DetailSheet(detail: $0) } }
    }

    private func status(_ facts: Supervision) -> some View {
        let large = textSize.isAccessibilitySize
        let head = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 10))
        return SettingsCard {
            head {
                HStack(spacing: 8) {
                    Circle().fill(facts.isOn ? Token.on : Token.ink3).frame(width: 9, height: 9)
                    Text((facts.isOn ? AssistantWords.assistantOn : AssistantWords.assistantPaused).said)
                        .font(.tilo(17, .semibold, relativeTo: .headline)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                }
                if !large { Spacer(minLength: 0) }
                Button((facts.isOn ? AssistantWords.pause : AssistantWords.resume).said) { model.setAssistantOn(!facts.isOn) }.buttonStyle(BoxButtonStyle(isMain: !facts.isOn))
            }.padding(.vertical, 14).bottomHairline()
            FactLine(key: .model, line: modelLine(facts)) { modelMenu(facts) }
            usage(facts.usage)
        }
    }

    private func modelMenu(_ facts: Supervision) -> some View {
        let rec = model.models.filter(\.isRecommended)
        return HStack(spacing: 6) {
            if model.isChoosingModel { ProgressView().controlSize(.mini) }
            Menu {
                if model.models.isEmpty { Text(AssistantWords.noModelNote.said); Button(AssistantWords.tryAgain.said) { model.loadModels() } }
                else {
                    if !rec.isEmpty { Section(AssistantWords.setupRecommendedModels.said) { modelButtons(rec, role: .mainThread, selected: facts.model) } }
                    Menu(AssistantWords.mainChat.said) { modelItems(for: .mainThread, selected: facts.model) }
                    Menu("\(AssistantWords.subAgents.said), \(AssistantWords.tasks.said)") { modelItems(for: .subAgentTask, selected: model.subAgentModel ?? facts.model) }
                }
                if !model.keyWays.isEmpty { Divider(); ForEach(model.keyWays) { way in Button(way.words) { model.take(way) } } }
            } label: { Text(AssistantWords.change.said).font(.tilo(14, .medium)).foregroundStyle(Token.asst) }.menuStyle(.borderlessButton).fixedSize()
        }
    }

    @ViewBuilder private func modelItems(for role: AssistantModel.ModelRole, selected: String?) -> some View {
        let rec = model.models.filter(\.isRecommended)
        if !rec.isEmpty {
            Section(AssistantWords.setupRecommendedModels.said) { modelButtons(rec, role: role, selected: selected) }
            Section(AssistantWords.setupAllModels.said) { modelButtons(model.models, role: role, selected: selected) }
        } else { modelButtons(model.models, role: role, selected: selected) }
    }

    private func modelButtons(_ choices: [ModelChoice], role: AssistantModel.ModelRole, selected: String?) -> some View {
        ForEach(choices) { c in
            Button { model.choose(c.id, for: role) } label: {
                if selected == c.name { Label("\(c.name) · \(c.provider)", systemImage: "checkmark") } else { Text("\(c.name) · \(c.provider)") }
            }
        }
    }

    private func modelLine(_ facts: Supervision) -> Wording.Line {
        let base = wording.model(facts)
        guard let sub = model.subAgentModel, !sub.isEmpty, sub != facts.model else { return base }
        return Wording.Line(first: base.first, second: "\(AssistantWords.subAgents.said), \(AssistantWords.tasks.said): \(sub)")
    }

    private func usage(_ usage: Supervision.Usage) -> some View {
        let spent = wording.spent(usage), disp = usage.spentDisplay(formattedKnown: spent.first), baseCap = spent.second ?? AssistantWords.spentToday.said
        let cap = disp.isKnown && usage.hasUnknownPrice ? "\(baseCap), \(AssistantWords.somePricesUnknown.said)" : baseCap
        let row = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(alignment: .lastTextBaseline, spacing: 10))
        let causeLayout = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 8))
        return VStack(alignment: .leading, spacing: 8) {
            row {
                figure(wording.messages(usage), AssistantWords.messagesToday.said, counted: usage.messagesToday != nil)
                figure(wording.tokens(usage), AssistantWords.tokensToday.said, counted: usage.tokensToday != nil)
                figure(disp.text, cap, counted: disp.isKnown)
            }
            if !usage.causes.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(usage.causes) { c in
                        causeLayout {
                            Text(c.label).font(.small125).foregroundStyle(Token.ink2)
                            if !textSize.isAccessibilitySize { Spacer(minLength: 8) }
                            HStack(spacing: 12) {
                                Text(AssistantWords.tokensShort.said(["count": wording.tokens(c.tokens)])).font(.small12).monospacedDigit().foregroundStyle(Token.ink3)
                                Text(c.costText(currency: usage.currency)).font(.small125).monospacedDigit().foregroundStyle(c.isUnknownPrice ? Token.ink2 : Token.ink)
                            }
                        }.padding(.horizontal, 8).padding(.vertical, 4).background(Token.raised, in: RoundedRectangle(cornerRadius: Measure.rowRadius)).accessibilityElement(children: .combine)
                    }
                }.padding(.top, 2)
            }
        }.padding(.vertical, 14)
    }

    private func figure(_ f: String, _ name: String, counted: Bool = true) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(f).font(counted ? .tilo(19, .semibold, relativeTo: .title3) : .body14).monospacedDigit().foregroundStyle(counted ? Token.ink : Token.ink2)
            Text(name).font(.small125).foregroundStyle(Token.ink2)
        }.frame(maxWidth: .infinity, alignment: .leading).accessibilityElement(children: .combine)
    }

    private func day(_ day: PersonDay?) -> some View {
        let workdays = (day.flatMap { $0.workdays != 0 ? DayChips.said($0.workdays, in: wording.locale) : nil }) ?? AssistantWords.dayUnset.said
        let hours = day.flatMap { d in d.starts.flatMap { s in d.ends.map { e in Wording.Line(first: DaySpan.said(from: s, to: e, in: wording.locale), second: DaySpan.length(from: s, to: e, in: wording.locale)) } } } ?? Wording.Line(first: AssistantWords.scheduleNoHours.said)
        return SettingsGroup(name: .howIWork) {
            HStack(spacing: 14) {
                if day?.intro == .paused { link(.setupResume) { model.startIntro() } }
                link(.change) { detail = .howIWork }.accessibilityLabel(AssistantWords.howIWorkChange.said)
            }
        } content: {
            FactLine(key: .scheduleWorkdays, line: Wording.Line(first: workdays))
            FactLine(key: .scheduleHours, line: hours)
            FactLine(key: .scheduleZone, line: Wording.Line(first: day?.trimmedZone.map(ZoneNames.said) ?? AssistantWords.dayUnset.said))
            FactLine(key: .scheduleQuiet, line: times(day?.quiet ?? [], named: .scheduleQuiet)) { more(day?.quiet ?? []) }
            FactLine(key: .scheduleFocus, line: times(day?.focus ?? [], named: .scheduleFocus), isLast: true) { more(day?.focus ?? []) }
        }
    }

    private func times(_ all: [PersonDay.Window], named kind: AssistantWords) -> Wording.Line {
        guard let first = all.first else { return Wording.Line(first: AssistantWords.none.said) }
        return Wording.Line(first: first.label.isEmpty ? kind.said : first.label, second: DaySpan.said(from: first.startMinute, to: first.endMinute, in: wording.locale))
    }
    @ViewBuilder private func more(_ all: [PersonDay.Window]) -> some View {
        if all.count > 1 { Tag(words: AssistantWords.moreCount.said(["count": String(all.count - 1)])) }
    }

    private func reach(_ facts: Supervision) -> some View {
        let mac = model.macContext, live = LiveReach(facts, mac)
        return SettingsGroup(name: .settingsReach) {
            FactLine(key: .connections, line: facts.connections.isEmpty ? live.line : wording.connections(facts),
                     tag: live.names.isEmpty ? nil : StatePill(words: AssistantWords.liveTag.said, tone: .on, isLive: true), attention: live.attention) {
                HStack(spacing: 14) { link(.manage) { detail = .connections }; link(.add) { model.begin(AssistantWords.addConnectionDraft.said) } }
            }
            if mac.isSupported {
                let said = macLine(mac)
                FactLine(key: .macContext, line: said.line, tag: said.works == nil && mac.hasSyncedData ? StatePill(words: AssistantWords.snapshotTag.said) : nil, works: said.works) { link(.manage) { detail = .thisMac } }
            }
            if let im = facts.iMessage, im.available {
                FactLine(key: .iMessage, line: iMessageLine(im)) { link(im.isConnected ? .manage : .connect) { model.openIMessageSetup() } }
            }
            FactLine(key: .logins, line: wording.logins(facts), isLast: true) { link(.open) { detail = .logins } }
        }
    }

    private func macLine(_ s: MacContextState) -> (line: Wording.Line, works: String?) {
        if let step = MacAnalysis.now(s) { let w = MacAnalysis.waits(s) ? AssistantWords.macStageQueued.said : step.named.said; return (Wording.Line(first: w, second: MacAnalysis.detail(s)), w) }
        if MacAnalysis.stopped(s) { return (Wording.Line(first: AssistantWords.macFailedTitle.said, second: MacAnalysis.detail(s) ?? s.lastError), nil) }
        return (Wording.Line(first: MacSnapshot.said(s, wording), second: AssistantWords.snapshotNote.said), nil)
    }

    private func iMessageLine(_ s: Supervision.IMessage) -> Wording.Line {
        if s.isConnected, let phone = s.connectedPhone {
            return Wording.Line(first: IMessageFormatting.displayPhone(phone),
                                second: s.optedOut ? AssistantWords.iMessageOptedOut.said : s.assistantNumber.map { AssistantWords.textNumber.said(["number": IMessageFormatting.displayPhone($0)]) })
        }
        return Wording.Line(first: AssistantWords.notConnected.said, second: AssistantWords.iMessageSubtitle.said)
    }

    private func knows(_ facts: Supervision) -> some View {
        SettingsGroup(name: .settingsKnows) {
            FactLine(key: .important, line: wording.importance(facts)) { link(.open) { detail = .importance } }
            FactLine(key: .hasLearned, line: learnedLine(facts), isLast: facts.mutedOffers.isEmpty) { link(.open) { detail = .learned } }
            if !facts.mutedOffers.isEmpty { FactLine(key: .mutedOffers, line: mutedOffersLine(facts.mutedOffers), isLast: true) { link(.open) { detail = .mutedOffers } } }
        }
    }

    private func works(_ facts: Supervision) -> some View {
        let dest = facts.trimmedDestinationNote
        return SettingsGroup(name: .settingsPlaces) {
            FactLine(key: .whereItWorks, line: wording.places(facts)) { link(.open) { detail = .places } }
            FactLine(key: .workspaces, line: wording.workspaces(facts), isLast: dest == nil) { link(.open) { detail = .workspaces } }
            if let dest { FactLine(key: .dataDestination, line: Wording.Line(first: dest, second: AssistantWords.dataDestinationNote.said), isLast: true) { Glyph(.lock, side: 14).foregroundStyle(Token.ink3).accessibilityHidden(true) } }
        }
    }

    private func learnedLine(_ facts: Supervision) -> Wording.Line {
        let base = wording.learned(facts)
        if base.second == nil, let first = facts.learned.first {
            let meta = [first.window?.trimmingCharacters(in: .whitespacesAndNewlines), first.confirmed ? AssistantWords.confirmed.said : nil].compactMap { $0?.isEmpty == false ? $0 : nil }
            if !meta.isEmpty { return Wording.Line(first: base.first, second: meta.joined(separator: " · ")) }
        }
        return base
    }

    private func mutedOffersLine(_ offers: [String]) -> Wording.Line {
        guard let first = offers.first else { return Wording.Line(first: AssistantWords.none.said) }
        let rest = Array(offers.dropFirst().prefix(1)) + (offers.count > 2 ? [AssistantWords.moreCount.said(["count": String(offers.count - 2)])] : [])
        return Wording.Line(first: first, second: rest.isEmpty ? nil : rest.joined(separator: " · "))
    }

    private func link(_ words: AssistantWords, _ action: @escaping () -> Void) -> some View { Button(words.said, action: action).buttonStyle(LinkStyle()).font(.tilo(14, .medium)) }

    private var reading: some View {
        HStack(spacing: 10) {
            Button { model.open(.main) } label: {
                HStack(spacing: 4) { Glyph(.back, side: 13, grows: false); Text(AssistantWords.conversation.said).font(.tilo(13, .medium, relativeTo: .callout)) }
                    .foregroundStyle(Token.asst).frame(minHeight: 28).contentShape(Rectangle())
            }.buttonStyle(.plain).keyboardShortcut(.cancelAction).accessibilityLabel(AssistantWords.backToConversation.said).tip(AssistantWords.backToConversation.said)
            Spacer(minLength: 0)
        }
    }
}

private struct SettingsCard<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View { VStack(alignment: .leading, spacing: 0) { content }.padding(.horizontal, 16).frame(maxWidth: .infinity, alignment: .leading).bordered(Token.content, radius: Measure.cardRadius) }
}

private struct SettingsGroup<Action: View, Content: View>: View {
    let name: AssistantWords; @ViewBuilder var action: Action; @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(name.said).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink2).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0); action
            }.padding(.horizontal, 4)
            SettingsCard { content }
        }
    }
}
private extension SettingsGroup where Action == EmptyView { init(name: AssistantWords, @ViewBuilder content: () -> Content) { self.init(name: name, action: { EmptyView() }, content: content) } }

private struct FactLine<Action: View>: View {
    let key: AssistantWords; let line: Wording.Line; var tag: StatePill?; var works: String?; var attention: String?; var isLast = false; @ViewBuilder var action: Action
    var body: some View {
        Group {
            #if os(iOS)
            VStack(alignment: .leading, spacing: 2) { HStack(alignment: .firstTextBaseline) { Text(key.said).font(.small125).foregroundStyle(Token.ink2); Spacer(minLength: 12); action }; said }
            #else
            HStack(alignment: .firstTextBaseline, spacing: 12) { Text(key.said).font(.body14).foregroundStyle(Token.ink2).frame(width: 119, alignment: .leading); said.frame(maxWidth: .infinity, alignment: .leading); action }
            #endif
        }.padding(.vertical, 11).bottomHairline(!isLast)
    }
    private var said: some View {
        VStack(alignment: .leading, spacing: 1) {
            if let works { WorkingMark(words: works) }
            else { Flow(spacing: 8, lineSpacing: 3) { Text(line.first).font(.body14).foregroundStyle(Token.ink).accessibilityLabel(line.first.spoken); if let tag { tag } } }
            if let second = line.second { Text(second).font(.small125).foregroundStyle(Token.ink2).accessibilityLabel(second.spoken) }
            if let attention { HStack(spacing: 5) { Circle().fill(Token.you).frame(width: 6, height: 6).accessibilityHidden(true); Text(attention).font(.tilo(12, .semibold, relativeTo: .caption)).foregroundStyle(Token.you) }.padding(.top, 2) }
        }.fixedSize(horizontal: false, vertical: true)
    }
}
private extension FactLine where Action == EmptyView {
    init(key: AssistantWords, line: Wording.Line, tag: StatePill? = nil, works: String? = nil, attention: String? = nil, isLast: Bool = false) {
        self.init(key: key, line: line, tag: tag, works: works, attention: attention, isLast: isLast) { EmptyView() }
    }
}

private struct DetailSheet: View {
    let detail: SupervisionView.Detail
    @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording; @Environment(\.dismiss) private var dismiss
    @State private var creatingProfile = false; @State private var newProfileName = ""; @State private var submittingProfile = false; @State private var openPart: MacPart?
    private var isLong: Bool { detail == .thisMac || detail == .connections }

    var body: some View {
        let facts = model.supervision
        VStack(alignment: .leading, spacing: 10) {
            SheetTitleBar(title: title) { dismiss() }
            ScrollView { VStack(alignment: .leading, spacing: 0) { rows(facts); if isEmpty(facts) { Fine(words: AssistantWords.none.said).padding(.vertical, 10) } }.frame(maxWidth: .infinity, alignment: .leading) }
        }.padding(16).frame(minWidth: 320, idealWidth: isLong ? 560 : 460, minHeight: 260, idealHeight: isLong ? 640 : 380).background(Token.content)
    }

    @ViewBuilder private func rows(_ f: Supervision) -> some View {
        switch detail {
        case .howIWork: EmptyView()
        case .connections: connectionsDetail(f)
        case .thisMac: MacContextPanel(mode: .supervision).padding(.top, 4)
        case .logins: ForEach(f.logins) { row(wording.said($0)) }; if let m = f.manager { row(wording.said(m)) }
        case .importance: ForEach(f.importance, id: \.self) { row($0) }; ForEach(f.situations, id: \.name) { row("\($0.name): \($0.value)") }
        case .learned:
            ForEach(f.learned) { learnedRow($0) }
            if f.learnedCount > f.learned.count { Fine(words: AssistantWords.moreCount.said(["count": String(f.learnedCount - f.learned.count)])).padding(.top, 10) }
        case .mutedOffers:
            ForEach(f.mutedOffers, id: \.self) { row($0) }
            if !f.mutedOffers.isEmpty { Fine(words: AssistantWords.mutedOffersNote.said).padding(.top, 10) }
        case .places: ForEach(f.places, id: \.name) { row("\($0.name), \($0.detail)") }
        case .workspaces: workspacesDetail(f)
        }
    }

    @ViewBuilder private func connectionsDetail(_ facts: Supervision) -> some View {
        if facts.connections.isEmpty { VStack(alignment: .leading, spacing: 2) { Text(AssistantWords.liveNone.said).font(.body14).foregroundStyle(Token.ink); Fine(words: AssistantWords.liveConnectionsNote.said) }.padding(.vertical, 10) }
        ForEach(facts.connections) { c in
            HStack(alignment: .center, spacing: 12) {
                VStack(alignment: .leading, spacing: 1) { Text(c.name).font(.tilo(14, .medium)).foregroundStyle(Token.ink); Text(AssistantWords.commandsCount.said(["count": String(c.commands)])).font(.small125).foregroundStyle(Token.ink2) }
                Spacer(minLength: 0); StatePill(words: (c.needsSignIn ? AssistantWords.signInNeeded : AssistantWords.connected).said, tone: c.needsSignIn ? .you : .on)
            }.padding(.vertical, 10).bottomHairline().accessibilityElement(children: .combine)
        }
        Button(AssistantWords.connectByAddress.said) { dismiss(); model.begin(AssistantWords.addConnectionDraft.said) }.buttonStyle(LinkStyle()).font(.small125).padding(.top, 12)
        if model.macContext.isSupported { MacLiveSection(open: $openPart, names: .macFoundHere, withWorkspace: false).padding(.top, 26) }
    }

    @ViewBuilder private func workspacesDetail(_ facts: Supervision) -> some View {
        let curID = facts.workspaceOptions.first(where: \.isCurrent)?.id
        if !facts.workspaceOptions.isEmpty {
            ForEach(facts.workspaceOptions) { ws in
                HStack(alignment: .center, spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(ws.name).font(.body14).foregroundStyle(Token.ink).fixedSize(horizontal: false, vertical: true)
                        if facts.profiles.count > 1 || ws.profileId != "default" { Text(AssistantWords.profileLabel.said(["name": ws.profileName])).font(.small12).foregroundStyle(Token.ink2) }
                    }
                    Spacer(minLength: 0)
                    if ws.isCurrent { StatePill(words: AssistantWords.activeWorkspace.said, tone: .on) }
                    else { Button(AssistantWords.switchWorkspace.said) { dismiss(); model.switchWorkspace(ws.id) }.buttonStyle(BoxButtonStyle()) }
                }.padding(.vertical, 10).bottomHairline()
            }
            Fine(words: AssistantWords.workspaceMemoriesKept.said).padding(.top, 10)
        } else {
            ForEach(facts.workspaces, id: \.self) { row($0) }
            if facts.workspaces.count == 1 { Fine(words: AssistantWords.worksInThis.said).padding(.top, 10) }
        }
        if let dest = facts.trimmedDestinationNote { Fine(words: "\(AssistantWords.dataDestination.said): \(dest)").padding(.top, 10) }
        let profiles = facts.profiles.isEmpty ? (facts.activeProfile.map { [$0] } ?? []) : facts.profiles
        VStack(alignment: .leading, spacing: 8) {
            Text(AssistantWords.assistantProfile.said).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink2).padding(.top, 16)
            ForEach(profiles) { p in
                HStack(alignment: .center, spacing: 10) {
                    Text(p.name).font(.body14).foregroundStyle(Token.ink); Spacer(minLength: 0)
                    if facts.activeProfile?.id == p.id { StatePill(words: AssistantWords.activeWorkspace.said, tone: .on) }
                    else { Button(AssistantWords.useProfile.said) { model.assignProfile(p.id, to: curID) }.buttonStyle(BoxButtonStyle()) }
                    if !p.isDefault { Button(AssistantWords.removeProfile.said) { model.deleteProfile(p.id) }.buttonStyle(LinkStyle()).font(.small125) }
                }.padding(.vertical, 8).bottomHairline()
            }
            if creatingProfile {
                VStack(alignment: .leading, spacing: 8) {
                    TextField(AssistantWords.newProfileNamePlaceholder.said, text: $newProfileName).textFieldStyle(.roundedBorder).font(.body14).disabled(submittingProfile).onSubmit(submitNewProfile)
                    Fine(words: AssistantWords.createProfileHint.said)
                    HStack(spacing: 8) {
                        Button(AssistantWords.cancel.said) { creatingProfile = false; newProfileName = "" }.buttonStyle(BoxButtonStyle()).disabled(submittingProfile)
                        Button(AssistantWords.createProfileAction.said, action: submitNewProfile).buttonStyle(BoxButtonStyle(isMain: true)).disabled(submittingProfile || newProfileName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }.padding(.top, 6)
            } else {
                VStack(alignment: .leading, spacing: 6) { Button(AssistantWords.createNewProfile.said) { creatingProfile = true }.buttonStyle(BoxButtonStyle()); Fine(words: AssistantWords.createProfileHint.said) }.padding(.top, 6)
            }
        }
    }

    private func submitNewProfile() {
        let trimmed = newProfileName.trimmingCharacters(in: .whitespacesAndNewlines); guard !trimmed.isEmpty, !submittingProfile else { return }
        submittingProfile = true
        Task { let ok = await model.createProfile(name: trimmed); submittingProfile = false; if ok { creatingProfile = false; newProfileName = ""; dismiss() } }
    }

    private var title: String {
        switch detail {
        case .howIWork: AssistantWords.howIWork.said; case .connections: AssistantWords.liveConnections.said; case .thisMac: AssistantWords.macContext.said
        case .logins: AssistantWords.logins.said; case .importance: AssistantWords.important.said; case .learned: AssistantWords.hasLearned.said
        case .mutedOffers: AssistantWords.mutedOffers.said; case .places: AssistantWords.whereItWorks.said; case .workspaces: AssistantWords.workspaces.said
        }
    }

    private func isEmpty(_ f: Supervision) -> Bool {
        switch detail {
        case .howIWork, .connections, .thisMac: false
        case .logins: f.logins.isEmpty && f.manager == nil; case .importance: f.importance.isEmpty && f.situations.isEmpty
        case .learned: f.learned.isEmpty; case .mutedOffers: f.mutedOffers.isEmpty; case .places: f.places.isEmpty
        case .workspaces: f.workspaces.isEmpty && f.workspaceOptions.isEmpty
        }
    }

    private func learnedRow(_ fact: Supervision.Learned) -> some View {
        let window = fact.window?.trimmingCharacters(in: .whitespacesAndNewlines)
        return HStack(alignment: .firstTextBaseline, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(fact.text).font(.body14).foregroundStyle(Token.ink).fixedSize(horizontal: false, vertical: true)
                Flow(spacing: 6, lineSpacing: 4) {
                    StatePill(words: (fact.confirmed ? AssistantWords.confirmed : AssistantWords.inferred).said, tone: fact.confirmed ? .on : .quiet)
                    if let window, !window.isEmpty {
                        HStack(spacing: 4) { Glyph(.clock, side: 11, grows: false).foregroundStyle(Token.ink3).accessibilityHidden(true); Text(window).font(.small12).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true) }
                    }
                }
            }
            Spacer(minLength: 0)
            Button(AssistantWords.forget.said) { model.forget(fact.id) }.buttonStyle(LinkStyle()).font(.tilo(13, .medium, relativeTo: .callout))
        }.padding(.vertical, 10).bottomHairline()
    }

    private func row(_ words: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) { Text(words).font(.body14).foregroundStyle(Token.ink).fixedSize(horizontal: false, vertical: true); Spacer(minLength: 0) }.padding(.vertical, 10).bottomHairline()
    }
}
