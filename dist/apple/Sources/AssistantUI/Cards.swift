import AssistantCore
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// The pieces of a conversation that are more than words: a secret it needs, a service that
// wants a sign-in, an event it set up, a brief.

enum CardEmphasis: Equatable, Sendable { case calm, waiting, quiet }

struct CardBox<Content: View>: View {
    let name, note: String; var emphasis: CardEmphasis = .calm; @ViewBuilder var content: Content
    @Environment(\.dynamicTypeSize) private var textSize
    var body: some View {
        let large = textSize.isAccessibilitySize, shape = RoundedRectangle(cornerRadius: Measure.bubbleRadius, style: .continuous)
        let head = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 12))
        VStack(alignment: .leading, spacing: 10) {
            head {
                Text(name).font(.tilo(14, emphasis == .quiet ? .medium : .semibold)).foregroundStyle(emphasis == .quiet ? Token.ink2 : Token.ink).fixedSize(horizontal: false, vertical: true)
                if !large { Spacer(minLength: 0) }
                if !note.isEmpty { Text(note).font(.small125).foregroundStyle(emphasis == .waiting ? Token.you : emphasis == .calm ? Token.ink2 : Token.ink3).accessibilityLabel(note.spoken) }
            }
            content
        }
        .padding(.leading, emphasis == .waiting ? 16 : 14).padding(.trailing, 14).padding(.vertical, 12).background(Token.raised, in: shape)
        .overlay(alignment: .leading) { if emphasis == .waiting { Rectangle().fill(Token.you).frame(width: 3).accessibilityHidden(true) } }
        .clipShape(shape).frame(maxWidth: Measure.bubbleWidth, alignment: .leading).frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct Settled: View {
    let words: String; var good = true
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 7) {
            if good { Glyph(.check, side: 14).foregroundStyle(Token.on) } else { Circle().fill(Token.ink3.opacity(0.65)).frame(width: 5, height: 5).accessibilityHidden(true) }
            Text(words).font(.tilo(13.5)).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
        }.accessibilityElement(children: .combine)
    }
}

struct QuietOutcomeLine: View {
    let words: String; var handledQuietly = true; var isImportant = false
    var body: some View {
        HStack(alignment: .center, spacing: 7) {
            if handledQuietly { Glyph(.check, side: 12).foregroundStyle(Token.on.opacity(0.85)) } else { Circle().fill(Token.ink3.opacity(0.6)).frame(width: 5, height: 5).accessibilityHidden(true) }
            Text(words).font(.tilo(13)).foregroundStyle(Token.ink2).lineLimit(1).truncationMode(.tail).multilineTextAlignment(.leading)
            if isImportant { ImportantMark() }; Spacer(minLength: 0)
        }.contentShape(Rectangle()).accessibilityElement(children: .combine)
    }
}

/// A secret the assistant needs. The field is the system's protected one, and what is typed in
/// it lives in this view alone until Save hands it to the vault: it is never part of a message,
/// a draft, a notification or a log.
struct SecretCard: View {
    let request: SecretRequest
    /// Dots to stand in the field for a picture of it filled. Nothing a person types comes this way.
    var pictured = ""
    @Environment(AssistantModel.self) private var model
    @State private var typed = ""
    @State private var saving = false
    #if os(macOS)
    @Environment(\.rosterSampleSecrets) private var samples
    #endif

    var body: some View {
        Bubble { MarkdownText(text: request.text) }
        #if os(macOS)
        RosterSecretBox(request: request, typed: $typed, saving: saving, pictured: !pictured.isEmpty,
                        save: save, fetch: { typed = ""; model.fetchSecret(for: request.id) })
            .padding(.top, 5)
            .onDisappear { typed = "" }
        #else
        CardBox(name: request.name,
                note: refused ? "" : AssistantWords.keptInVault.said,
                emphasis: request.state == .waiting ? .waiting : .quiet) {
            switch request.state {
            case .waiting:
                ProtectedField(typed: $typed, label: AssistantWords.secretField.said(["name": request.name]), submit: save)
                Flow(spacing: 8, lineSpacing: 8) {
                    Button(AssistantWords.save.said, action: save)
                        .buttonStyle(BoxButtonStyle(isMain: true))
                        .disabled(typed.isEmpty || saving)
                    if let manager = request.manager {
                        Button(AssistantWords.getFromManager.said(["manager": manager])) {
                            typed = ""
                            model.fetchSecret(for: request.id)
                        }
                        .buttonStyle(BoxButtonStyle())
                    }
                }
                Fine(words: AssistantWords.secretFine.said)
            case .kept:
                Settled(words: AssistantWords.secretKept.said)
            case .declined:
                Settled(words: AssistantWords.secretDeclined.said, good: false)
            case .refused(let why):
                Settled(words: why.isEmpty ? AssistantWords.secretDeclined.said : why, good: false)
            }
        }
        .onAppear { if typed.isEmpty { typed = pictured } }
        .onDisappear { typed = "" }
        #endif
    }

    /// Whether where the secret belongs did not take it: nothing of it is kept then, and the
    /// card does not say beside its name that the vault keeps it.
    private var refused: Bool {
        if case .refused = request.state { return true }
        return false
    }

    private func save() {
        guard !saving else { return }
        let secret: Secret
        if !typed.isEmpty {
            secret = Secret(typed)
        } else {
            #if os(macOS)
            guard let sample = samples[request.id] else { return }
            secret = sample
            #else
            return
            #endif
        }
        // The field is emptied before the secret leaves: it is held in one place at a time.
        typed = ""
        saving = true
        Task {
            _ = await model.keep(secret, for: request.id)
            saving = false
        }
    }
}

/// The system's protected field behind its lock: the one field of the app that a secret is typed
/// into, for the card that asks for a secret and for the one that links a provider. What is
/// typed lives in the card's own state until its button hands it on, and it is out of sight
/// while the app is not in front.
struct ProtectedField: View {
    @Binding var typed: String
    /// What the field is for, as it is read out.
    let label: String
    let submit: () -> Void
    @Environment(\.coversSecrets) private var covered

    var body: some View {
        HStack(spacing: 10) {
            Glyph(.lock).foregroundStyle(Token.ink3)
            SecureField("", text: $typed)
                .textFieldStyle(.plain)
                .font(.tiloMono(14))
                .foregroundStyle(Token.ink2)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .onSubmit(submit)
                .accessibilityLabel(label)
                .accessibilityHidden(covered)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(Token.content, in: RoundedRectangle(cornerRadius: 9))
        .overlay {
            // Out of sight while the app is not in front: not how long it is, not a dot of it.
            if covered {
                HStack(spacing: 10) {
                    Glyph(.lock).foregroundStyle(Token.ink3)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Token.content, in: RoundedRectangle(cornerRadius: 9))
                .accessibilityHidden(true)
            }
        }
    }
}

/// What stands between the person and their assistant's first answer, said in the main chat
/// where that answer would stand: the assistant being set up, why it could not be, the provider
/// to link, the model to choose.
struct SetupStep: View {
    @Environment(AssistantModel.self) private var model
    /// The models that can be chosen since a provider was linked here: the choice stays in the
    /// conversation until the person made it, or went on writing.
    @State private var offered: [ModelChoice] = []

    var body: some View {
        Group {
            if model.joinStops || model.reach == .unreachable {
                // ReachLine / WayInOffer speaks for a device whose page is not open; showing a
                // setup prompt beside it (especially Try again -> makeAssistant) contradicts it.
                EmptyView()
            } else {
                switch model.setup {
                case .findingAssistant:
                    // The look every start makes. The window says over the message field that it
                    // waits for Tilo, and nothing stands here.
                    EmptyView()
                case .makingWorkspace:
                    // Their server has been making their own workspace for a while: said here, so
                    // that nobody takes the wait for a window that stopped.
                    Fine(words: AssistantWords.makingWorkspace.said).padding(.leading, 12)
                case .makingAssistant:
                    // The first time: an assistant is being made for a person who keeps none.
                    HStack(spacing: 10) {
                        ProgressView().controlSize(.small)
                        Text(AssistantWords.makingAssistant.said).font(.body14).foregroundStyle(Token.ink2)
                    }
                    .padding(.leading, 12)
                    .accessibilityElement(children: .combine)
                case .assistantStopped(let reason):
                    Bubble { Text(reason == .paused ? AssistantWords.assistantPaused.said : AssistantWords.assistantOffHost.said) }
                    Button(AssistantWords.checkAssistant.said) { model.makeAssistant() }.buttonStyle(BoxButtonStyle())
                case .noAssistant(let why):
                    Bubble { MarkdownText(text: why) }
                    Button(AssistantWords.tryAgain.said) { model.makeAssistant() }.buttonStyle(BoxButtonStyle(isMain: true))
                case .needsProvider(let providers):
                    ProviderCard(providers: providers) { offered = $0 }
                case .needsModel(let models):
                    if let step = model.keyStep { back(to: step) } else { ModelCard(models: models) }
                case .unknown, .ready:
                    if let step = model.keyStep {
                        back(to: step)
                    } else if !offered.isEmpty {
                        ModelCard(models: offered, answers: model.supervision.model)
                    }
                }
            }
        }
        .onChange(of: model.conversation(.main).items.count) { offered = [] }
    }

    /// The provider step as a person comes back to it from the assistant view, with the
    /// provider they asked for picked. A step asked for anew begins anew.
    private func back(to step: AssistantModel.KeyStep) -> some View {
        ProviderCard(providers: step.providers, picked: step.picked, again: true) { offered = $0 }.id(step.picked)
    }
}

struct ProviderConnectingNotice: View {
    let providerName: String; var prominent = false
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: prominent ? 10 : 9, style: .continuous)
        HStack(spacing: prominent ? 12 : 10) {
            ProgressView().controlSize(prominent ? .regular : .small)
            VStack(alignment: .leading, spacing: prominent ? 3 : 2) {
                Text(AssistantWords.setupConnectingProvider.said(["name": providerName])).font(prominent ? .tilo(14, .semibold) : .tilo(13.5, .medium)).foregroundStyle(Token.ink)
                Text(AssistantWords.setupVerifyingKey.said).font(prominent ? .small125 : .small12).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, prominent ? 16 : 12).padding(.vertical, prominent ? 16 : 10).frame(maxWidth: .infinity, alignment: .leading)
        .background(Token.content, in: shape).overlay { if prominent { shape.strokeBorder(Token.asst.opacity(0.35), lineWidth: 1) } }.accessibilityElement(children: .combine)
    }
}

struct ProviderKeyEntryBlock: View {
    enum Style { case onboarding, card }
    let provider: ProviderChoice; @Binding var typed: String; let style: Style
    var onLinked: (([ModelChoice]) -> Void)?; var onCancel: (() -> Void)?
    @Environment(AssistantModel.self) private var model; @Environment(\.accessibilityReduceMotion) private var reduced
    private var trimmedTyped: String { typed.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        Group {
            if model.isLinkingProvider { ProviderConnectingNotice(providerName: provider.name, prominent: style == .onboarding) } else { entryContent }
        }.animation(reduced ? nil : .easeOut(duration: Motion.fast), value: model.isLinkingProvider)
    }

    @ViewBuilder private var entryContent: some View {
        let fieldLabel = AssistantWords.providerKey.said(["name": provider.name]), submitTitle = ProviderCard.button(for: provider)
        VStack(alignment: .leading, spacing: 10) {
            if style == .onboarding {
                HStack(alignment: .firstTextBaseline, spacing: 8) { Text(AssistantWords.setupApiKeySection.said(["name": provider.name])).font(.tilo(12.5, .semibold)).foregroundStyle(Token.ink); Spacer(minLength: 8); keyLink }
                HStack(spacing: 8) {
                    ProtectedField(typed: $typed, label: fieldLabel, submit: link).overlay { RoundedRectangle(cornerRadius: 9).strokeBorder(Token.line, lineWidth: 1) }
                    Button(AssistantWords.setupPasteKey.said, action: pasteKey).buttonStyle(BoxButtonStyle()).disabled(model.isLinkingProvider)
                }
                if let problem = model.problem { SetupInlineProblem(problem: problem) }
                Button(submitTitle, action: link).buttonStyle(SetupPrimaryButtonStyle()).disabled(trimmedTyped.isEmpty || model.isLinkingProvider)
            } else {
                if provider.keyURL != nil { HStack { Spacer(minLength: 0); keyLink } }
                ProtectedField(typed: $typed, label: fieldLabel, submit: link)
                Flow(spacing: 8, lineSpacing: 8) {
                    Button(submitTitle, action: link).buttonStyle(BoxButtonStyle(isMain: true)).disabled(trimmedTyped.isEmpty || model.isLinkingProvider)
                    if let onCancel { Button(AssistantWords.notNow.said) { typed = ""; onCancel() }.buttonStyle(BoxButtonStyle()) }
                }
            }
        }
    }

    @ViewBuilder private var keyLink: some View {
        if let keyURL = provider.keyURL {
            let label = AssistantWords.setupGetKey.said(["name": provider.name])
            Link(destination: keyURL) { HStack(spacing: 3) { Text(label); Text("↗").accessibilityHidden(true) }.font(.tilo(12.5, .medium)).foregroundStyle(Token.asst) }.accessibilityLabel(label)
        }
    }

    private func pasteKey() {
        #if os(macOS)
        let pasted = model.pasteboard.string(forType: .string) ?? ""
        #else
        let pasted = model.pasteboard.string ?? ""
        #endif
        let cleaned = pasted.trimmingCharacters(in: .whitespacesAndNewlines); if !cleaned.isEmpty { typed = cleaned }
    }

    private func link() {
        let raw = trimmedTyped; guard !raw.isEmpty, !model.isLinkingProvider else { return }
        let key = Secret(raw); typed = ""; model.dismissProblem()
        Task { if await model.link(provider.id, key: key) { onLinked?(model.models) } }
    }
}

extension ModelChoice {
    var spokenName: String { provider.isEmpty ? name : "\(name), \(provider)" }
}

struct ModelPickerMenu: View {
    let models: [ModelChoice]; let label: String; var fontSize: CGFloat = 14
    var current: ModelChoice.ID?
    let onPick: (ModelChoice) -> Void

    private func option(_ choice: ModelChoice) -> some View {
        let selected = choice.id == current
        return Button { onPick(choice) } label: {
            if selected { Label(choice.name, systemImage: "checkmark") }
            else { Text(choice.name) }
        }
        .disabled(!choice.isEnabled)
        .accessibilityLabel(Text(verbatim: choice.spokenName))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    var body: some View {
        let providers = ModelCard.providers(of: models)
        Menu {
            if providers.count > 1 {
                ForEach(providers, id: \.self) { p in Section(p) { ForEach(models.filter { $0.provider == p }) { option($0) } } }
            } else { ForEach(models) { option($0) } }
        } label: { Text(label).font(.tilo(fontSize, .medium)).foregroundStyle(Token.asst) }.menuStyle(.borderlessButton).fixedSize()
    }
}

/// The provider step: no provider is linked, so the main chat says so and offers the step. The
/// person picks a provider and types a key of their own into the protected field, the same one
/// a secret is typed into. What is typed lives in this view alone until the button hands it to
/// their vault; the app has no other field for a key. A person who linked a provider comes back
/// to this same step from the assistant view, for another key or another provider.
struct ProviderCard: View {
    let providers: [ProviderChoice]
    /// Whether the person came back to the step: a provider is linked, and the step can be put away.
    let again: Bool
    /// Called with the models that can be chosen once the provider is linked.
    let linked: ([ModelChoice]) -> Void
    @Environment(AssistantModel.self) private var model
    @State private var picked: ProviderChoice.ID?
    @State private var typed = ""

    init(providers: [ProviderChoice], picked: ProviderChoice.ID? = nil, again: Bool = false, linked: @escaping ([ModelChoice]) -> Void) {
        self.providers = providers
        self.again = again
        self.linked = linked
        _picked = State(initialValue: picked)
    }

    /// What the step says over its box. At the first start: that no provider is linked. To a
    /// person who came back: that the key typed takes the place of the one kept, or that a
    /// provider is to be chosen.
    static func says(of provider: ProviderChoice?, again: Bool) -> String {
        guard again, let provider else { return AssistantWords.needsProvider.said }
        return provider.isLinked ? AssistantWords.anotherKeyStep.said(["name": provider.name]) : AssistantWords.anotherProviderStep.said
    }

    /// What the step's button says: the provider is linked, or a linked one is given this key.
    static func button(for provider: ProviderChoice) -> String {
        (provider.isLinked ? AssistantWords.useKey : AssistantWords.linkProvider).said(["name": provider.name])
    }

    var body: some View {
        let provider = providers.first(where: { $0.id == picked }) ?? providers.first
        Bubble { MarkdownText(text: ProviderCard.says(of: provider, again: again)) }
        if let provider {
            CardBox(name: provider.name, note: AssistantWords.keptInVault.said, emphasis: .waiting) {
                if providers.count > 1 {
                    Flow(spacing: 8, lineSpacing: 8) {
                        ForEach(providers) { choice in
                            Button(choice.name) {
                                // A key typed for one provider is not handed to another.
                                if choice.id != provider.id { typed = "" }
                                picked = choice.id
                            }
                            .buttonStyle(BoxButtonStyle())
                            .opacity(choice.id == provider.id ? 1 : 0.6)
                            .disabled(model.isLinkingProvider)
                            .accessibilityAddTraits(choice.id == provider.id ? .isSelected : [])
                        }
                    }
                }
                ProviderKeyEntryBlock(
                    provider: provider,
                    typed: $typed,
                    style: .card,
                    onLinked: linked,
                    onCancel: again ? { model.putAwayKeyStep() } : nil
                )
                Fine(words: AssistantWords.secretFine.said)
            }
            .onDisappear { typed = "" }
        }
    }
}

/// The models a linked provider offers, for the person to choose the one the main chat answers
/// on. They are the ones the person's server listed; nothing here names a model.
struct ModelCard: View {
    let models: [ModelChoice]
    /// The model the main chat answers on already, by its name, where the person came back to
    /// the provider step: their choice stands, and they can change it here.
    var answers: String?
    @Environment(AssistantModel.self) private var model
    @State private var chosen: ModelChoice?

    /// The providers the offered models are of, each once, in the order they are offered.
    static func providers(of models: [ModelChoice]) -> [String] {
        var named: [String] = []
        for choice in models where !named.contains(choice.provider) { named.append(choice.provider) }
        return named
    }

    /// What the box says beside its name: the chosen model's provider, or the one provider
    /// every offered model is of. Where models of several are offered and none is chosen yet,
    /// it names no provider: the menu tells them apart.
    static func note(chosen: ModelChoice?, among models: [ModelChoice]) -> String {
        if let chosen { return chosen.provider }
        let named = providers(of: models)
        return named.count == 1 ? named[0] : ""
    }

    var body: some View {
        // What it answers on now, as the person's Tilo says it: a model chosen a moment ago is
        // said once Tilo has taken it, so no two answers stand here at once.
        let named = answers ?? chosen?.name
        Bubble { MarkdownText(text: (answers == nil ? AssistantWords.needsModel : AssistantWords.keyTaken).said) }
        CardBox(name: AssistantWords.model.said,
                note: ModelCard.note(chosen: chosen, among: models),
                emphasis: named == nil ? .waiting : .quiet) {
            if let named { Settled(words: AssistantWords.answersOn.said(["model": named])) }
            ModelPickerMenu(
                models: models,
                label: (named == nil ? AssistantWords.chooseModel : AssistantWords.change).said
            ) { choice in
                chosen = choice
                model.choose(choice.id)
            }
        }
    }
}

/// A service the person named by its address: its name as it gives it, what it offers, and
/// the person's yes and no. Where it wants a sign-in, the yes opens the server-hosted sign-in
/// start page in the system browser and lets the live stream settle the card once finished.
struct ConnectionCard: View {
    let offer: ConnectionOffer
    @Environment(AssistantModel.self) private var model
    @State private var isStarting = false
    @State private var awaitingSignIn = false

    var body: some View {
        Bubble { MarkdownText(text: offer.text) }
        CardBox(name: offer.name, note: offer.note, emphasis: offer.state == .waiting ? .waiting : .quiet) {
            switch offer.state {
            case .waiting:
                if awaitingSignIn {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(spacing: 8) { ProgressView().controlSize(.small); Fine(words: AssistantWords.waitingForSignIn.said) }
                        Flow(spacing: 8, lineSpacing: 8) {
                            Button(AssistantWords.openBrowserAgain.said) { Task { await authenticate() } }
                                .buttonStyle(BoxButtonStyle(isMain: true)).disabled(isStarting)
                            Button(AssistantWords.cancel.said) { cancelSignIn() }.buttonStyle(BoxButtonStyle())
                        }
                    }
                } else {
                    Flow(spacing: 8, lineSpacing: 8) {
                        Button(isStarting ? AssistantWords.openingSignIn.said : offer.yes) { Task { await authenticate() } }
                            .buttonStyle(BoxButtonStyle(isMain: true)).disabled(isStarting)
                        Button(AssistantWords.notNow.said) { model.decline(offer.id) }.buttonStyle(BoxButtonStyle()).disabled(isStarting)
                    }
                }
            case .connected:
                Settled(words: AssistantWords.connected.said)
            case .declined:
                Settled(words: AssistantWords.notConnected.said, good: false)
            }
        }
        .onChange(of: offer.state) { _, state in if state != .waiting { cancelSignIn() } }
        .onDisappear { cancelSignIn() }
    }

    private func cancelSignIn() { awaitingSignIn = false; isStarting = false }

    private func authenticate() async {
        guard !isStarting else { return }
        isStarting = true; defer { isStarting = false }
        guard let page = await model.authenticate(offer.id, returnTo: SignInReturn.hosted) else { awaitingSignIn = false; return }
        awaitingSignIn = true
        #if os(macOS)
        let opened = NSWorkspace.shared.open(page)
        #else
        let opened = await UIApplication.shared.open(page, options: [:])
        #endif
        if !opened { awaitingSignIn = false; model.showProblem(AssistantWords.signInCouldNotOpen.said) }
    }
}

/// A small rounded word: `.tag`.
struct Tag: View {
    let words: String
    var surface: Token = .raised

    var body: some View {
        Text(words).font(.tag115).foregroundStyle(Token.ink2)
            .padding(.horizontal, 9).padding(.vertical, 2)
            .background(surface, in: Capsule())
    }
}

/// An event the assistant set up, shown for review: its filter, its note, and the answers.
struct EventCardView: View {
    let card: EventCard
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording

    private var isWaiting: Bool {
        card.settled == nil && card.answer == nil && !card.choices.isEmpty
    }

    var body: some View {
        // A card that stands under the assistant's own answer says nothing above its box.
        if !card.text.isEmpty { Bubble { MarkdownText(text: card.text) } }
        CardBox(name: card.automation.title,
                note: card.settled == .undone ? CardActionCopy.removeAutomationNote : wording.state(card.automation),
                emphasis: isWaiting ? .waiting : .quiet) {
            let tags = wording.cardTags(card.automation)
            if !tags.isEmpty {
                Flow(spacing: 8, lineSpacing: 6) {
                    ForEach(tags, id: \.self) { Tag(words: $0, surface: .content) }
                }
            }
            // What the event keeps, where its person asked to see it, and what became of a press.
            if let shown = card.shown { MarkdownText(text: shown) }
            if let settled = card.settled {
                Settled(words: CardActionCopy.eventSettledText(for: settled), good: settled != .undone)
            }
            if let chosen = card.answer, let choice = card.choices.first(where: { $0.id == chosen }) {
                Settled(words: AssistantWords.youChose.said(["answer": CardActionCopy.eventChoiceTitle(for: choice)]))
            } else if !card.choices.isEmpty {
                Flow(spacing: 8, lineSpacing: 8) {
                    ForEach(card.choices) { choice in
                        let title = CardActionCopy.eventChoiceTitle(for: choice)
                        let button = Button(title) { model.answer(card.question, with: choice.id) }
                            .buttonStyle(BoxButtonStyle(isMain: choice.isMain))
                        if let hint = CardActionCopy.eventChoiceHint(for: choice) {
                            button.accessibilityHint(hint)
                        } else {
                            button
                        }
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(AssistantWords.waitsForAnswer.said)
            }
        }
    }
}

/// What the person should know before something begins.
struct BriefView: View {
    let brief: Brief
    let isImportant: Bool

    var body: some View {
        Flow(spacing: 7, lineSpacing: 4) {
            EyeChip()
            Text(brief.title).foregroundStyle(Token.ink)
            if isImportant { ImportantMark() }
        }
        .font(.line135)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
        Bubble { MarkdownText(text: brief.text) }
    }
}
