import AssistantCore
import SwiftUI

struct SetupStepperBar: View {
    let activeStep: Int; var includeMacStep = false; var onSelectStep: ((Int) -> Void)?
    private var steps: [(Int, String)] {
        ([AssistantWords.setupStepConnect.said, AssistantWords.setupStepModel.said] + (includeMacStep ? [AssistantWords.setupStepMac.said] : []) + [AssistantWords.setupStepPersonalize.said])
            .enumerated().map { ($0.offset + 1, $0.element) }
    }
    var body: some View {
        Flow(spacing: 8, lineSpacing: 6) {
            ForEach(steps, id: \.0) { i, title in
                let done = i < activeStep, current = i == activeStep
                if done, i >= 2, let onSelectStep {
                    Button { onSelectStep(i) } label: { pill(i, title, done, current) }.buttonStyle(.plain).accessibilityLabel("\(i). \(title)")
                } else {
                    pill(i, title, done, current).accessibilityElement(children: .combine).accessibilityLabel("\(i). \(title)").accessibilityAddTraits(current ? .isSelected : [])
                }
            }
        }
    }
    private func pill(_ i: Int, _ title: String, _ done: Bool, _ cur: Bool) -> some View {
        HStack(spacing: 5) {
            ZStack {
                Circle().fill(done ? Token.on : (cur ? Token.asst : Token.raised)).frame(width: 18, height: 18)
                if done { Drawn(.tick, side: 16, grows: false).foregroundStyle(Token.content) }
                else { Text("\(i)").font(.tilo(10.5, .semibold)).monospacedDigit().foregroundStyle(cur ? Token.content : Token.ink3) }
            }
            Text(title).font(.tilo(12, cur ? .semibold : .medium)).foregroundStyle(cur ? Token.ink : (done ? Token.on : Token.ink3)).lineLimit(1)
        }
        .padding(.leading, 4).padding(.trailing, 10).padding(.vertical, 4)
        .capsuleGround(done ? Token.onTint : (cur ? Token.asstTint : Token.raised), edge: cur ? Token.asst : (done ? Token.on : Token.line)).contentShape(Capsule())
    }
}

struct SetupFunnelView: View {
    @Environment(AssistantModel.self) private var model; @Environment(\.dynamicTypeSize) private var textSize
    var topInset: CGFloat = 0

    var body: some View {
        VStack(spacing: 0) {
            header; Hairline()
            if model.isInSetupProcess { ConversationView(chat: .main); ReachLine(); Composer(chat: .main).layoutPriority(1) }
            else { SetupStepSurface(); ReachLine() }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity).background(Token.content)
        .accessibilityElement(children: .contain).accessibilityLabel(AssistantWords.setupFunnelBanner.said)
    }

    private var header: some View {
        let inChat = model.isInSetupProcess, topics = model.setupTopics, copy = stepCopy
        let layout = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10)) : AnyLayout(HStackLayout(alignment: .top, spacing: 12))
        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                if model.canStepBackInSetup {
                    Button { model.stepBackInSetup() } label: { HStack(spacing: 4) { Glyph(.back, side: 12, grows: false); Text(AssistantWords.back.said) } }
                        .buttonStyle(BoxButtonStyle()).accessibilityLabel(AssistantWords.back.said)
                }
                Mark(side: 20)
                Text(customProfileName.flatMap { inChat ? AssistantWords.setupProfileBanner.said(["name": $0]) : nil } ?? AssistantWords.setupFunnelBanner.said)
                    .font(.tilo(12, .semibold)).foregroundStyle(Token.asst).lineLimit(1)
                Spacer(minLength: 8)
                if inChat {
                    HStack(spacing: 8) {
                        Button(AssistantWords.setupSkipForNow.said) { model.pauseIntro() }.buttonStyle(BoxButtonStyle())
                        Button(AssistantWords.setupFinish.said) { model.finishIntro() }
                            .buttonStyle(BoxButtonStyle(isMain: topics.contains(where: \.done) || !model.conversation(.main).items.isEmpty))
                    }.disabled(model.finishingIntro)
                }
            }
            if case .assistantStopped = model.setup {
                EmptyView()
            } else {
                SetupStepperBar(activeStep: model.setupStepIndex, includeMacStep: model.macContext.isSupported, onSelectStep: { model.jumpToSetupStep($0) })
            }
            layout {
                VStack(alignment: .leading, spacing: 3) {
                    Text(copy.title).font(.tilo(17, .semibold, relativeTo: .headline)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                    if let sub = copy.subtitle { Text(sub).font(.small125).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true) }
                }
                if !textSize.isAccessibilitySize { Spacer(minLength: 0) }
            }
            if inChat {
                Flow(spacing: 6, lineSpacing: 6) {
                    ForEach(topics) { t in
                        HStack(spacing: 5) {
                            if t.done { Drawn(.tick, side: 13, grows: false).foregroundStyle(Token.on) }
                            else { Circle().strokeBorder(Token.ink3, lineWidth: 1.2).frame(width: 8, height: 8) }
                            Text(t.label).font(.tilo(11.5, t.done ? .semibold : .medium)).foregroundStyle(t.done ? Token.on : Token.ink2).lineLimit(1)
                        }
                        .padding(.horizontal, 9).padding(.vertical, 4).capsuleGround(t.done ? Token.onTint : Token.content, edge: t.done ? Token.on : Token.line)
                        .accessibilityElement(children: .combine).accessibilityLabel(t.done ? "\(t.label), \(AssistantWords.done.said)" : t.label)
                    }
                }
            }
        }
        .frame(maxWidth: Measure.column, alignment: .leading).padding(.horizontal, Measure.rowGutter).padding(.top, topInset + 14).padding(.bottom, 14)
        .frame(maxWidth: .infinity).background(Token.asstTint.opacity(0.55))
    }

    private var customProfileName: String? {
        guard let active = model.supervision.activeProfile, !active.isDefault else { return nil }
        let t = active.name.trimmingCharacters(in: .whitespacesAndNewlines); return t.isEmpty ? nil : t
    }

    private var stepCopy: (title: String, subtitle: String?) {
        if let back = model.setupBackStep {
            return switch back {
            case .provider: (AssistantWords.setupModelTitle.said, AssistantWords.setupModelSubtitle.said)
            case .model: (AssistantWords.setupChooseModelTitle.said, AssistantWords.setupChooseModelSubtitle.said)
            case .macContext: (AssistantWords.setupMacTitle.said, AssistantWords.setupMacSubtitle.said)
            }
        }
        if model.needsMacContextSetup { return (AssistantWords.setupMacTitle.said, AssistantWords.setupMacSubtitle.said) }
        if model.isInSetupProcess {
            return (customProfileName.map { AssistantWords.setupProfileTitle.said(["name": $0]) } ?? AssistantWords.setupPersonalizeTitle.said, AssistantWords.setupPersonalizeSubtitle.said)
        }
        return switch model.setup {
        case .needsProvider: (AssistantWords.setupModelTitle.said, AssistantWords.setupModelSubtitle.said)
        case .needsModel: (AssistantWords.setupChooseModelTitle.said, AssistantWords.setupChooseModelSubtitle.said)
        case .makingWorkspace, .makingAssistant, .unknown, .findingAssistant: (AssistantWords.setupPreparingTitle.said, AssistantWords.setupPreparingSubtitle.said)
        case .noAssistant: (AssistantWords.assistantUnavailable.said, nil)
        case .assistantStopped(let reason): (reason == .paused ? AssistantWords.assistantPaused.said : AssistantWords.assistantOffHost.said, nil)
        case .ready: (AssistantWords.setupPersonalizeTitle.said, AssistantWords.setupPersonalizeSubtitle.said)
        }
    }
}

private struct SetupStepSurface: View {
    @Environment(AssistantModel.self) private var model
    private var showsMacStep: Bool { model.setupBackStep.map { $0 == .macContext } ?? (model.setup == .ready && model.needsMacContextSetup) }
    private var verticalInset: CGFloat {
        #if os(macOS)
        if showsMacStep, model.macContext.learning == .legacyPage { return 23 }
        // Give the picker room before it scrolls. The enclosing frame still centers a card that fits.
        if let step = model.setupBackStep { return step == .model && !model.models.isEmpty ? 8 : 28 }
        if case .needsModel = model.setup { return 8 }
        if showsMacStep, case .offered(let review) = model.macContext.learning {
            // Keep the entire no-limit disclosure and actions visible at 880 × 560.
            return review.limit == .unmetered ? 18 : 23
        }
        #endif
        return 28
    }

    var body: some View {
        GeometryReader { space in
            ScrollView {
                VStack(spacing: 16) {
                    if model.joinStops || model.reach == .unreachable { EmptyView() }
                    else if let back = model.setupBackStep {
                        switch back {
                        case .provider:
                            if model.providers.isEmpty { statusCard(AssistantWords.setupPreparingSubtitle.said).onAppear { model.loadModels() } }
                            else { SetupProviderForm(providers: model.providers, isRevisiting: true) }
                        case .model:
                            if model.models.isEmpty { statusCard(AssistantWords.setupPreparingSubtitle.said).onAppear { model.loadModels() } }
                            else { SetupModelForm(models: model.models, isRevisiting: true) }
                        case .macContext: MacContextPanel(mode: .onboarding).frame(maxWidth: 560, alignment: .leading)
                        }
                    } else {
                        switch model.setup {
                        case .needsProvider(let p): SetupProviderForm(providers: p)
                        case .needsModel(let m): SetupModelForm(models: m)
                        case .noAssistant(let why): SetupCardContainer { MarkdownText(text: why); Button(AssistantWords.tryAgain.said) { model.makeAssistant() }.buttonStyle(SetupPrimaryButtonStyle()) }
                        case .assistantStopped:
                            SetupCardContainer {
                                Text(AssistantWords.assistantStoppedNote.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                                Button(AssistantWords.checkAssistant.said) { model.makeAssistant() }.buttonStyle(SetupPrimaryButtonStyle())
                            }
                        case .makingWorkspace: statusCard(AssistantWords.makingWorkspace.said)
                        case .makingAssistant: statusCard(AssistantWords.makingAssistant.said)
                        case .unknown, .findingAssistant: statusCard(AssistantWords.setupPreparingSubtitle.said)
                        case .ready:
                            if model.needsMacContextSetup { MacContextPanel(mode: .onboarding).frame(maxWidth: 560, alignment: .leading) }
                            else { statusCard(AssistantWords.setupStartingAssistant.said) }
                        }
                    }
                }
                .padding(.horizontal, Measure.rowGutter).padding(.vertical, verticalInset)
                .frame(maxWidth: .infinity, minHeight: space.size.height, alignment: showsMacStep ? .top : .center)
            }.scrollBounceBehavior(.basedOnSize)
        }
    }
    private func statusCard(_ msg: String) -> some View {
        SetupCardContainer { HStack(spacing: 12) { ProgressView().controlSize(.regular); Text(msg).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true) }.accessibilityElement(children: .combine) }
    }
}

private struct SetupCardContainer<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View { VStack(alignment: .leading, spacing: 18) { content }.padding(24).frame(maxWidth: 500, alignment: .leading).bordered(Token.raised, radius: 14) }
}

struct SetupInlineProblem: View {
    let problem: String; @Environment(AssistantModel.self) private var model
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(problem).font(.small125).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
            Button { model.dismissProblem() } label: { Glyph(.x, side: 11).contentShape(Rectangle().inset(by: -7)) }
                .buttonStyle(.plain).foregroundStyle(Token.ink3).accessibilityLabel(AssistantWords.close.said).tip(AssistantWords.close.said)
        }.padding(.horizontal, 12).padding(.vertical, 9).background(Token.youTint, in: RoundedRectangle(cornerRadius: Measure.rowRadius))
    }
}

private struct SetupProviderForm: View {
    let providers: [ProviderChoice]; var isRevisiting = false
    @Environment(AssistantModel.self) private var model; @State private var picked: ProviderChoice.ID?; @State private var typed = ""
    var body: some View {
        let provider = providers.first { $0.id == picked } ?? providers.first
        SetupCardContainer {
            Text(AssistantWords.needsProvider.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
            if let provider {
                if providers.count > 1 {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(AssistantWords.setupProviderSection.said).font(.tilo(12.5, .semibold)).foregroundStyle(Token.ink)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 160), spacing: 10)], spacing: 10) {
                            ForEach(providers) { choice in
                                let selected = choice.id == provider.id
                                Button(choice.name) { if choice.id != provider.id { typed = "" }; picked = choice.id }
                                    .buttonStyle(ProviderTileButtonStyle(isSelected: selected)).disabled(model.isLinkingProvider).accessibilityAddTraits(selected ? .isSelected : [])
                            }
                        }
                    }
                }
                ProviderKeyEntryBlock(provider: provider, typed: $typed, style: .onboarding)
                HStack(alignment: .firstTextBaseline, spacing: 6) { Glyph(.lock, side: 12).foregroundStyle(Token.ink3); Fine(words: AssistantWords.secretFine.said) }
                if isRevisiting { HStack { Spacer(minLength: 0); Button(AssistantWords.chooseModel.said) { model.returnFromSetupBackStep() }.buttonStyle(BoxButtonStyle()) } }
            }
        }.onDisappear { typed = "" }
    }
}

/// A projection of the same catalogue that supplies the menu. Never persist a quick pick.
struct SetupModelPicks {
    let current: ModelChoice.ID?
    let rows: [ModelChoice]

    init(_ models: [ModelChoice]) {
        let eligible = models.filter(\.isEnabled)
        let requests = eligible.filter(\.isRequestModel)
        let active = requests.count == 1 ? requests.first : nil
        current = active?.id
        let recommended = eligible.filter(\.isRecommended)
        var picks: [ModelChoice] = []
        func include(_ model: ModelChoice?) {
            guard let model, !picks.contains(where: { $0.id == model.id }) else { return }
            picks.append(model)
        }
        if recommended.isEmpty {
            include(active?.isSetupFallback == true ? active : eligible.first(where: \.isSetupFallback))
        }
        include(active)
        for choice in recommended.isEmpty ? eligible : recommended {
            include(choice)
            if picks.count == 3 { break }
        }
        rows = picks
    }
}

private struct SetupModelForm: View {
    let models: [ModelChoice]; var isRevisiting = false
    #if os(macOS)
    private let providerInk = Token.ink2
    #else
    private let providerInk = Token.ink3
    #endif
    @Environment(AssistantModel.self) private var model; @Environment(\.accessibilityReduceMotion) private var reduced
    private func pick(_ c: ModelChoice) { guard !model.isChoosingModel else { return }; model.dismissProblem(); Task { _ = await model.chooseModel(c.id) } }

    var body: some View {
        let picks = SetupModelPicks(models)
        SetupCardContainer {
            Text(AssistantWords.needsModel.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
            if model.isChoosingModel {
                HStack(spacing: 12) { ProgressView().controlSize(.regular); Text(AssistantWords.setupStartingAssistant.said).font(.tilo(14, .semibold)).foregroundStyle(Token.ink) }
                    .padding(16).frame(maxWidth: .infinity, alignment: .leading).bordered(Token.content, edge: Token.asst.opacity(0.35), radius: 10).accessibilityElement(children: .combine)
            } else {
                if !picks.rows.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(AssistantWords.setupRecommendedModels.said).font(.tilo(12.5, .semibold)).foregroundStyle(Token.ink)
                        VStack(spacing: 8) {
                            ForEach(picks.rows) { c in
                                let active = picks.current == c.id
                                Button { pick(c) } label: {
                                    HStack(spacing: 10) {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(c.name).font(.tilo(14, .medium)).foregroundStyle(Token.ink)
                                            if !c.provider.isEmpty { Text(c.provider).font(.small12).foregroundStyle(providerInk) }
                                        }
                                        Spacer(minLength: 8)
                                        if active { Glyph(.check, side: 14).foregroundStyle(Token.on).accessibilityHidden(true) }
                                        else { Glyph(.back, side: 12, grows: false).rotationEffect(.degrees(180)).foregroundStyle(Token.asst) }
                                    }
                                    .padding(.horizontal, 14).padding(.vertical, 11).frame(maxWidth: .infinity, alignment: .leading)
                                    .bordered(active ? Token.onTint : Token.content, edge: active ? Token.on : Token.line, radius: 10)
                                    .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                                }.buttonStyle(.plain).accessibilityLabel(Text(verbatim: c.spokenName))
                                    .accessibilityAddTraits(active ? .isSelected : [])
                            }
                        }
                    }
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text(AssistantWords.setupAllModels.said).font(.tilo(12.5, .semibold)).foregroundStyle(Token.ink2)
                    ModelPickerMenu(models: models, label: AssistantWords.chooseModel.said, fontSize: 13.5, current: picks.current, onPick: pick)
                        .padding(.horizontal, 12).padding(.vertical, 8).background(Token.content, in: RoundedRectangle(cornerRadius: 9))
                        .overlay { RoundedRectangle(cornerRadius: 9).strokeBorder(Token.line, lineWidth: 1) }.fixedSize()
                }
                if isRevisiting { HStack { Spacer(minLength: 0); Button(AssistantWords.setupMacContinue.said) { model.returnFromSetupBackStep() }.buttonStyle(BoxButtonStyle()) } }
                if let problem = model.problem { SetupInlineProblem(problem: problem) }
            }
        }.animation(reduced ? nil : .easeOut(duration: Motion.fast), value: model.isChoosingModel)
    }
}

private struct ProviderTileButtonStyle: ButtonStyle {
    let isSelected: Bool; @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 8) {
            configuration.label.font(.tilo(13.5, isSelected ? .semibold : .medium)).foregroundStyle(isSelected ? Token.ink : Token.ink2).lineLimit(1)
            Spacer(minLength: 4)
            if isSelected { Glyph(.check, side: 14).foregroundStyle(Token.asst).accessibilityHidden(true) }
        }
        .padding(.horizontal, 12).padding(.vertical, 10).frame(maxWidth: .infinity, alignment: .leading)
        .bordered(isSelected ? Token.asstTint : Token.content, edge: isSelected ? Token.asst : Token.line, radius: 10, lineWidth: isSelected ? 1.5 : 1)
        .opacity(configuration.isPressed ? 0.75 : (isEnabled ? 1 : 0.55)).contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

struct SetupPrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        let s = RoundedRectangle(cornerRadius: 10, style: .continuous)
        configuration.label.font(.tilo(14, .semibold)).foregroundStyle(Token.content).padding(.horizontal, 16).padding(.vertical, 11).frame(maxWidth: .infinity)
            .background(Token.ink, in: s).opacity(configuration.isPressed ? 0.75 : (isEnabled ? 1 : 0.4)).contentShape(s)
    }
}
