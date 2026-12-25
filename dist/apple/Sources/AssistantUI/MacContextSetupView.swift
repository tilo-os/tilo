import AssistantCore
import SwiftUI
import UniformTypeIdentifiers

enum MacPart: String { case permissions, sources, backups, apps, mail, keys, projects, passwords }

struct MacContextPanel: View {
    enum Mode { case onboarding, supervision }
    let mode: Mode; @Environment(AssistantModel.self) private var model; @State private var open: MacPart?
    init(mode: Mode, opens: MacPart? = nil) { self.mode = mode; _open = State(initialValue: opens) }

    var body: some View {
        VStack(alignment: .leading, spacing: 26) {
            VStack(alignment: .leading, spacing: 10) {
                MacProgressCard(mode: mode)
                if let error = model.macContext.lastError, !error.isEmpty {
                    Text(error).font(.small125).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.vertical, 9)
                        .background(Token.youTint, in: RoundedRectangle(cornerRadius: Measure.rowRadius, style: .continuous))
                } else if let problem = model.problem, !problem.isEmpty { SetupInlineProblem(problem: problem) }
            }
            if model.macContext.allowsLocalContext || model.macContext.isScanning {
                MacSnapshotSection(open: $open)
                if mode == .onboarding { MacLiveSection(open: $open) }
                MacBringSection(open: $open)
            }
            if mode == .supervision, model.macContext.isBriefingReady { MacUnderstandsSection() }
        }.onAppear { model.refreshMacContextStatus() }
            .task(id: model.macContext.allowsLocalContext) {
                if model.macContext.allowsLocalContext && (mode == .supervision || !model.macContext.isBriefingReady) {
                    model.refreshMacContextPermissions()
                }
            }.pollMacAnalysis(model)
    }
}

extension View {
    func pollMacAnalysis(_ model: AssistantModel) -> some View {
        task(id: model.macContext.isAnalyzing) {
            while !Task.isCancelled && model.macContext.isAnalyzing {
                try? await Task.sleep(for: .seconds(5))
                guard !Task.isCancelled, model.macContext.isAnalyzing else { return }
                model.refreshMacContextStatus()
            }
        }
    }
}

struct MacProgressCard: View {
    let mode: MacContextPanel.Mode
    @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording; @Environment(\.accessibilityReduceMotion) private var reduced
    private var state: MacContextState { model.macContext }
    private enum Phase: Equatable {
        #if os(macOS)
        case learning(MacLearning)
        #endif
        case idle, going(MacAnalysis), ready, stopped, kept, check(MacContextState.ContextCheck)
    }
    private var phase: Phase {
        #if os(macOS)
        if mode == .onboarding, state.learning != .idle { return .learning(state.learning) }
        #endif
        if let check = state.contextCheck, !(mode == .onboarding && state.canReleaseIntroduction) { return .check(check) }
        if let step = MacAnalysis.now(state) { return .going(step) }
        if MacAnalysis.stopped(state) { return .stopped }
        if mode == .onboarding, state.isBriefingReady { return .ready }
        return state.hasSyncedData ? .kept : .idle
    }
    private var since: Date? { state.lastSyncedAt.flatMap { let g = Date().timeIntervalSince($0); return g >= 0 && g < 3600 ? $0 : nil } }

    var body: some View {
        let phase = phase
        VStack(alignment: .leading, spacing: 14) {
            switch phase {
            #if os(macOS)
            case .learning(let learning):
                MacLearningCard(learning: learning)
            #endif
            case .check(let check):
                let title: AssistantWords = switch check {
                case .checking: .macChecking
                case .held: .macHeld
                case .unfinished: .macUnfinished
                case .unavailable: .macUnavailable
                }
                Text(title.said).font(.tilo(15, .semibold)).accessibilityAddTraits(.isHeader)
                if check == .unfinished || check == .held, let detail = MacAnalysis.detail(state) {
                    Text(detail).font(.small125).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                }
                if check != .checking { checkStatus }
            case .idle:
                HStack(alignment: .top, spacing: 10) {
                    Glyph(.lock, side: 15).foregroundStyle(Token.ink3).padding(.top, 2)
                    Text(AssistantWords.setupMacPrivacyNote.said).font(.small125).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                }
                presses { scanButton(mode == .onboarding ? .setupMacScanAndContinue : .macContextScanNow) }
            case .going(let step):
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        WritingDots(writes: true, dot: 2.8, pitch: 4.4, lift: 2.6).frame(width: 12, height: 10)
                        Text((MacAnalysis.waits(state) ? AssistantWords.macStageQueued : step.named).said).font(.tilo(15, .semibold)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                        if step != .scan, let since { ElapsedClock(since: since).font(.small125).foregroundStyle(Token.ink2) }
                    }.accessibilityElement(children: .combine)
                    if let detail = MacAnalysis.detail(state) { Text(detail).font(.small125).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true) }
                }
                stepsList(now: step)
                if mode == .onboarding { presses { Fine(words: AssistantWords.macAnalyzingNote.said) } }
            case .ready:
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) { Glyph(.check, side: 17).foregroundStyle(Token.on); Text(AssistantWords.macReadyTitle.said).font(.tilo(17, .semibold, relativeTo: .headline)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader) }
                    Text(AssistantWords.macReadyBody.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                }
                stepsList(now: nil)
                Button(AssistantWords.setupMacContinue.said) { model.completeMacContextOnboarding() }.buttonStyle(SetupPrimaryButtonStyle()).keyboardShortcut(.defaultAction)
            case .stopped:
                VStack(alignment: .leading, spacing: 4) {
                    Text(AssistantWords.macFailedTitle.said).font(.tilo(15, .semibold)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                    if let why = MacAnalysis.detail(state) ?? state.lastError, !why.isEmpty { Text(why).font(.small125).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true) }
                }
                if let attempt = state.reviewRetry {
                    Button(AssistantWords.tryAgain.said) { model.retryMacReview(attempt) }
                        .buttonStyle(BoxButtonStyle(isMain: true)).disabled(model.retryingMacReview)
                }
                checkStatus.disabled(model.retryingMacReview)
            case .kept:
                VStack(alignment: .leading, spacing: 2) { Text(MacSnapshot.said(state, wording)).font(.tilo(15, .semibold)).foregroundStyle(Token.ink); Fine(words: (mode == .onboarding ? AssistantWords.macNoBriefingYet : AssistantWords.snapshotNote).said) }
                if mode == .onboarding { presses { scanButton(.macScanAgain) } }
                else { HStack(spacing: 10) { scanButton(.macContextScanNow); Spacer(minLength: 8); Button(AssistantWords.macContextClearAll.said) { model.clearMacContext(source: nil) }.buttonStyle(LinkStyle()).font(.small125) } }
            }
        }
        .padding(16).frame(maxWidth: .infinity, alignment: .leading).background(Token.raised, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .animation(reduced ? nil : .easeOut(duration: Motion.base), value: phase).accessibilityElement(children: .contain)
    }

    private func stepsList(now: MacAnalysis?) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach(MacAnalysis.allCases) { step in
                let done = now.map { step.rawValue < $0.rawValue } ?? true, goes = now == step
                HStack(spacing: 10) {
                    Group {
                        if done { Glyph(.check, side: 15, grows: false).foregroundStyle(Token.on) }
                        else if goes { WritingDots(writes: true, dot: 2.4, pitch: 3.8, lift: 2.2) }
                        else { Circle().strokeBorder(Token.ink3, lineWidth: 1.5).frame(width: 9, height: 9) }
                    }.frame(width: 16, height: 16)
                    Text(step.named.said).font(.tilo(14, goes ? .medium : .regular)).foregroundStyle(goes ? Token.ink : (done ? Token.ink2 : Token.ink3))
                    if step == .scan, done, state.totalItemsCount > 0 { Text(AssistantWords.macItemsRead.said(["count": state.totalItemsCount.formatted()])).font(.small12).foregroundStyle(Token.ink3) }
                }.accessibilityElement(children: .combine).accessibilityValue(done ? AssistantWords.done.said : (goes ? AssistantWords.atWork.said : ""))
            }
        }
    }

    private var checkStatus: some View {
        Button(AssistantWords.checkAssistant.said) { model.refreshMacContextStatus() }
            .buttonStyle(BoxButtonStyle(isMain: true))
    }

    private func scanButton(_ words: AssistantWords) -> some View {
        Button(words.said) { if mode == .onboarding { model.scanMacContextAndContinue() } else { model.scanMacContextNow() } }.buttonStyle(BoxButtonStyle(isMain: true)).disabled(state.enabledSources.isEmpty)
    }
    private func presses<Buttons: View>(@ViewBuilder _ buttons: () -> Buttons) -> some View {
        HStack(spacing: 10) {
            buttons(); Spacer(minLength: 8)
            if mode == .onboarding, state.allowsLocalContext { Button(AssistantWords.setupSkipForNow.said) { model.completeMacContextOnboarding() }.buttonStyle(.plain).font(.small125).foregroundStyle(Token.ink2) }
        }
    }
}

private struct MacSectionHead<Action: View>: View {
    let name, note: AssistantWords; @ViewBuilder var action: Action
    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) { Text(name.said).font(.tilo(14, .semibold)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader); Fine(words: note.said) }
            Spacer(minLength: 0); action
        }.padding(.bottom, 6)
    }
}
private extension MacSectionHead where Action == EmptyView { init(name: AssistantWords, note: AssistantWords) { self.init(name: name, note: note) { EmptyView() } } }

struct MacPartRow<Content: View>: View {
    let part: MacPart; let sign: Drawn.Kind; let name: AssistantWords; let said: String
    var pill: StatePill?; var isLast = false; @Binding var open: MacPart?; @ViewBuilder var content: Content
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        let isOpen = open == part
        VStack(alignment: .leading, spacing: 0) {
            Button {
                let next: MacPart? = isOpen ? nil : part
                if reduced { open = next } else { withAnimation(.easeOut(duration: Motion.base)) { open = next } }
            } label: {
                HStack(spacing: 10) {
                    Drawn(sign, side: 15).foregroundStyle(Token.ink2).frame(width: 26, height: 26).background(Token.raised, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    VStack(alignment: .leading, spacing: 1) { Text(name.said).font(.tilo(14, .medium)).foregroundStyle(Token.ink); Text(said).font(.small125).foregroundStyle(Token.ink2).lineLimit(2).multilineTextAlignment(.leading) }
                    Spacer(minLength: 8); if let pill { pill }; Chevron().rotationEffect(.degrees(isOpen ? 90 : 0))
                }.padding(.vertical, 9)
            }.buttonStyle(RowLift()).accessibilityElement(children: .combine).accessibilityAddTraits(isOpen ? .isSelected : [])
            if isOpen { content.padding(.leading, 36).padding(.top, 2).padding(.bottom, 14).transition(.opacity) }
            if !isLast { Hairline() }
        }
    }
}

private struct MacLine<Content: View>: View {
    var isLast = false; @ViewBuilder var content: Content
    var body: some View { VStack(alignment: .leading, spacing: 6) { content }.padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading).bottomHairline(!isLast) }
}
private struct MacRow<Lead: View, Trail: View, Extra: View>: View {
    var isLast = false; var spacing: CGFloat = 10; @ViewBuilder var lead: Lead; @ViewBuilder var trail: Trail; @ViewBuilder var extra: Extra
    var body: some View { MacLine(isLast: isLast) { HStack(spacing: spacing) { lead; Spacer(minLength: 8); trail }; extra } }
}
private extension MacRow where Extra == EmptyView {
    init(isLast: Bool = false, spacing: CGFloat = 10, @ViewBuilder lead: () -> Lead, @ViewBuilder trail: () -> Trail) { self.init(isLast: isLast, spacing: spacing, lead: lead, trail: trail) { EmptyView() } }
}
private struct MacTextField: View {
    let prompt: AssistantWords; @Binding var text: String
    var body: some View { TextField(prompt.said, text: $text).textFieldStyle(.plain).font(.small125).padding(.horizontal, 10).padding(.vertical, 6).overlay { RoundedRectangle(cornerRadius: 9).strokeBorder(Token.line, lineWidth: 1) } }
}
private struct SecretLine: View {
    let label: String; @Binding var typed: String; let button: String; let submit: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            ProtectedField(typed: $typed, label: label, submit: submit).overlay { RoundedRectangle(cornerRadius: 9).strokeBorder(Token.line, lineWidth: 1) }
                .overlay(alignment: .leading) { if typed.isEmpty { Text(label).font(.small125).foregroundStyle(Token.ink3).lineLimit(1).padding(.leading, 38).padding(.trailing, 8).allowsHitTesting(false).accessibilityHidden(true) } }
            Button(button, action: submit).buttonStyle(BoxButtonStyle()).disabled(typed.isEmpty)
        }
    }
}
private func statePill(_ w: AssistantWords, _ tone: StatePill.Tone = .quiet) -> StatePill { StatePill(words: w.said, tone: tone) }
@ViewBuilder private func rowProblem(_ words: String?) -> some View { if let words, !words.isEmpty { Text(words).font(.small12).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true) } }
private func dictBinding(_ d: Binding<[String: String]>, _ k: String) -> Binding<String> { Binding(get: { d.wrappedValue[k] ?? "" }, set: { d.wrappedValue[k] = $0 }) }
private func submitDictSecret(_ d: Binding<[String: String]>, _ k: String, trim: Bool = false, run: @escaping @MainActor (Secret) async -> Void) {
    let raw = d.wrappedValue[k] ?? "", v = trim ? raw.trimmingCharacters(in: .whitespacesAndNewlines) : raw
    guard !v.isEmpty else { return }
    let secret = Secret(v)
    d.wrappedValue[k] = ""
    Task { @MainActor in await run(secret) }
}

struct MacSnapshotSection: View {
    @Binding var open: MacPart?; @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording
    @State private var backupPasswords: [String: String] = [:]
    private var state: MacContextState { model.macContext }

    var body: some View {
        let backups = state.localBackups, kinds: [MacContextPermissionKind] = [.contacts, .calendar, .reminders, .fullDiskAccess]
        let allowed = kinds.filter { state.permissions.state(for: $0) == .granted }.count
        VStack(alignment: .leading, spacing: 0) {
            MacSectionHead(name: .snapshotTitle, note: .snapshotNote)
            MacPartRow(part: .permissions, sign: .shield, name: .macContextPermissions, said: AssistantWords.macAllowedCount.said(["granted": String(allowed), "total": String(kinds.count)]), open: $open) { permissions }
            MacPartRow(part: .sources, sign: .laptop, name: .macContextSources, said: AssistantWords.macSourcesOn.said(["count": String(state.enabledSources.count), "total": String(MacContextSource.allCases.count)]), isLast: backups.isEmpty, open: $open) { sources }
            if !backups.isEmpty {
                MacPartRow(part: .backups, sign: .phone, name: .macBackups, said: AssistantWords.counted(backups.count, one: .foundOne, many: .foundMany),
                           pill: backups.contains { $0.status == .needsPassword } ? statePill(.macPasswordNeeded, .you) : nil, isLast: true, open: $open) {
                    VStack(spacing: 0) { ForEach(backups) { backup($0, isLast: $0.id == backups.last?.id) } }
                }
            }
        }
    }

    private var permissions: some View {
        let granted = state.permissions.fullDiskAccess == .granted
        return VStack(spacing: 0) {
            ForEach([(MacContextSource.contacts.label, MacContextPermissionKind.contacts), (MacContextSource.calendar.label, .calendar), (MacContextSource.reminders.label, .reminders)], id: \.0) { title, kind in
                MacRow { Text(title).font(.body14).foregroundStyle(Token.ink) } trail: {
                    switch state.permissions.state(for: kind) {
                    case .granted: statePill(.macContextGranted, .on)
                    case .notDetermined: Button(AssistantWords.macContextGrant.said) { model.requestMacContextPermission(kind) }.buttonStyle(BoxButtonStyle())
                    case .denied, .unavailable: Button(AssistantWords.macContextOpenSettings.said) { model.openMacContextSettings(kind) }.buttonStyle(LinkStyle()).font(.small125)
                    }
                }
            }
            MacRow(isLast: true) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(AssistantWords.macFullDisk.said).font(.body14).foregroundStyle(Token.ink)
                    Text(AssistantWords.macFullDiskFor.said).font(.small12).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                }
            } trail: {
                if granted { statePill(.macContextGranted, .on) } else { Button(AssistantWords.macContextOpenSettings.said) { model.openMacContextSettings(.fullDiskAccess) }.buttonStyle(BoxButtonStyle()) }
            } extra: { if !granted { Fine(words: AssistantWords.macContextFullDiskDetail.said) } }
        }
    }

    private var sources: some View {
        let all = MacContextSource.allCases
        return VStack(spacing: 0) {
            ForEach(all) { src in
                let isOn = state.enabledSources.contains(src), allowed = state.permissions.state(for: src.permissionKind) == .granted, count = state.itemCounts[src] ?? 0
                MacRow(isLast: src == all.last) {
                    VStack(alignment: .leading, spacing: 2) {
                        Flow(spacing: 6, lineSpacing: 2) {
                            Text(src.label).font(.body14).foregroundStyle(isOn ? Token.ink : Token.ink2)
                            if count > 0 { Tag(words: count == 1 ? AssistantWords.macItemOne.said : AssistantWords.macContextItemsCount.said(["count": count.formatted()])) }
                            else if isOn, !allowed { Text((src.requiresFullDiskAccess ? AssistantWords.macNeedsFullDisk : AssistantWords.macNeedsPermission).said).font(.tag115).foregroundStyle(Token.ink3) }
                        }
                        Text(src.detail).font(.small12).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                    }
                } trail: {
                    Toggle(src.label, isOn: Binding(get: { state.enabledSources.contains(src) }, set: { model.setMacContextSource(src, enabled: $0) })).toggleStyle(SwitchLook()).labelsHidden().disabled(state.isScanning)
                }
            }
        }
    }

    private func backup(_ item: MacLocalBackupItem, isLast: Bool) -> some View {
        MacRow(isLast: isLast, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(item.deviceName).font(.body14).foregroundStyle(Token.ink)
                Flow(spacing: 8, lineSpacing: 2) {
                    if !item.productType.isEmpty { Text(item.productType) }; if !item.iosVersion.isEmpty { Text("iOS \(item.iosVersion)") }; if let d = item.lastBackupDate { Text(wording.day(d)) }
                }.font(.small12).foregroundStyle(Token.ink2)
            }
        } trail: {
            switch item.status {
            case .analyzed: StatePill(words: item.extractedCount > 0 ? AssistantWords.macReadCount.said(["count": item.extractedCount.formatted()]) : AssistantWords.macBackupRead.said, tone: .on)
            case .unlocking: HStack(spacing: 6) { ProgressView().controlSize(.mini); Text(AssistantWords.macBackupReading.said).font(.tag115).foregroundStyle(Token.ink2) }
            case .needsPassword: statePill(.macPasswordNeeded, .you); case .discovered: statePill(.macBackupOnScan); case .failed: statePill(.macFailed, .you)
            }
        } extra: {
            if item.status == .needsPassword {
                Fine(words: AssistantWords.macBackupEncrypted.said)
                SecretLine(label: AssistantWords.macBackupPassword.said, typed: dictBinding($backupPasswords, item.id), button: AssistantWords.macUnlock.said) { submitDictSecret($backupPasswords, item.id) { _ = await model.unlockLocalDeviceBackup(item.id, password: $0) } }
            }
            rowProblem(item.error)
        }
    }
}

struct MacLiveSection: View {
    @Binding var open: MacPart?; var names = AssistantWords.liveConnections; var withWorkspace = true
    @Environment(AssistantModel.self) private var model
    @State private var mailPasswords: [String: String] = [:]; @State private var passphrases: [String: String] = [:]
    @State private var mcpTokens: [String: String] = [:]; @State private var mcpClientIds: [String: String] = [:]; @State private var mcpClientSecrets: [String: String] = [:]
    @State private var mcpOAuthOpen: Set<String> = []; @State private var addServiceOpen = false; @State private var customServiceAddress = ""
    @State private var addApiKeyOpen = false; @State private var customKeyOrigin = ""; @State private var customKeyUsername = ""; @State private var customKeySecret = ""
    private var state: MacContextState { model.macContext }

    var body: some View {
        let apps = state.mcpConnections, workspace = withWorkspace ? model.supervision.connections.filter { h in !apps.contains { $0.name == h.name } } : []
        let mail = state.mailAccounts.filter { $0.status != .standardOAuth }, keys = state.devAuthItems
        VStack(alignment: .leading, spacing: 0) {
            MacSectionHead(name: names, note: .liveConnectionsNote) {
                Button { model.autoConnectMacServices() } label: {
                    HStack(spacing: 6) { if state.isAutoConnecting { ProgressView().controlSize(.mini) }; Text((state.isAutoConnecting ? AssistantWords.macFinding : AssistantWords.macFind).said) }
                }.buttonStyle(BoxButtonStyle()).disabled(state.isAutoConnecting || state.isScanning)
            }
            MacPartRow(part: .apps, sign: .nodes, name: .macApps, said: Self.said(connected: apps.filter { $0.status == .connected }.count + workspace.filter { !$0.needsSignIn }.count, found: apps.count + workspace.count),
                       pill: Self.pill(waits: apps.filter { [.discovered, .needsBrowserAuth, .needsToken, .failed].contains($0.status) }.count + workspace.filter(\.needsSignIn).count), open: $open) { appRows(apps, workspace: workspace) }
            MacPartRow(part: .mail, sign: .mail, name: .macMail, said: Self.said(connected: mail.filter { $0.status == .connected }.count, found: mail.count),
                       pill: Self.pill(waits: mail.filter { [.needsPassword, .failed].contains($0.status) }.count), open: $open) { mailRows(mail) }
            MacPartRow(part: .keys, sign: .key, name: .macDevAuth, said: Self.said(connected: keys.filter { $0.status == .connected }.count, found: keys.count),
                       pill: Self.pill(waits: keys.filter { $0.status == .needsPassphrase }.count), isLast: true, open: $open) { keyRows(keys) }
        }
    }

    static func said(connected: Int, found: Int) -> String {
        if connected > 0 { return AssistantWords.counted(connected, one: .liveCountOne, many: .liveCountMany) }
        return found > 0 ? AssistantWords.counted(found, one: .liveNoneFoundOne, many: .liveNoneFoundMany) : AssistantWords.liveNone.said
    }
    static func pill(waits: Int) -> StatePill? { waits > 0 ? StatePill(words: AssistantWords.counted(waits, one: .needYouOne, many: .needYouMany), tone: .you) : nil }
    private var nothingFound: some View { Fine(words: AssistantWords.macFindNote.said).padding(.vertical, 6) }
    private func addBlock(_ title: AssistantWords, open: Binding<Bool>, @ViewBuilder body: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Button(title.said) { open.wrappedValue.toggle() }.buttonStyle(LinkStyle()).font(.small125).padding(.vertical, 6)
            if open.wrappedValue { body().padding(.bottom, 6) }
        }
    }

    @ViewBuilder private func appRows(_ apps: [MacMCPConnectionItem], workspace: [Supervision.Connection]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if apps.isEmpty, workspace.isEmpty { nothingFound }
            else {
                let waiting = apps.filter { !$0.requiresCredentials && ($0.status == .needsBrowserAuth || $0.status == .discovered) }
                ForEach(workspace) { held in
                    MacRow(isLast: apps.isEmpty && held.id == workspace.last?.id) {
                        VStack(alignment: .leading, spacing: 2) { Text(held.name).font(.body14).foregroundStyle(Token.ink); Text(AssistantWords.commandsCount.said(["count": String(held.commands)])).font(.small12).foregroundStyle(Token.ink2) }
                    } trail: { statePill(held.needsSignIn ? .signInNeeded : .connected, held.needsSignIn ? .you : .on) }.accessibilityElement(children: .combine)
                }
                if waiting.count > 1 { Button(AssistantWords.macAuthorizeAll.said) { model.authorizeAllMacMCPs() }.buttonStyle(LinkStyle()).font(.small125).padding(.vertical, 6) }
                ForEach(apps) { item in
                    MacRow(isLast: item.id == apps.last?.id) {
                        VStack(alignment: .leading, spacing: 2) { Text(item.name).font(.body14).foregroundStyle(Token.ink); Text(item.address).font(.small12).foregroundStyle(Token.ink2).lineLimit(1).truncationMode(.middle) }
                    } trail: {
                        switch item.status {
                        case .connected: statePill(.connected, .on)
                        case .needsBrowserAuth, .discovered: Button(AssistantWords.macAuthorize.said) { model.authorizeMacMCP(item.id) }.buttonStyle(BoxButtonStyle())
                        case .needsToken: statePill(.macCredentialsNeeded, .you); case .connecting: ProgressView().controlSize(.mini)
                        case .failed: Button(AssistantWords.tryAgain.said) { model.authorizeMacMCP(item.id) }.buttonStyle(BoxButtonStyle())
                        }
                    } extra: {
                        if item.status == .needsToken {
                            SecretLine(label: AssistantWords.macAccessToken.said, typed: dictBinding($mcpTokens, item.id), button: AssistantWords.connect.said) { submitDictSecret($mcpTokens, item.id, trim: true) { _ = await model.connectMacMCPWithToken(item.id, token: $0) } }
                            Button(AssistantWords.macUseOAuthApp.said) { if mcpOAuthOpen.remove(item.id) == nil { mcpOAuthOpen.insert(item.id) } }.buttonStyle(LinkStyle()).font(.small12).padding(.top, 2)
                            if mcpOAuthOpen.contains(item.id) {
                                VStack(alignment: .leading, spacing: 6) {
                                    MacTextField(prompt: .macClientId, text: dictBinding($mcpClientIds, item.id))
                                    SecretLine(label: AssistantWords.macClientSecret.said, typed: dictBinding($mcpClientSecrets, item.id), button: AssistantWords.macSignInBrowser.said) {
                                        let cid = (mcpClientIds[item.id] ?? "").trimmingCharacters(in: .whitespacesAndNewlines), csec = (mcpClientSecrets[item.id] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                                        guard !cid.isEmpty else { return }; mcpClientSecrets[item.id] = ""
                                        Task { _ = await model.authorizeMacMCP(item.id, clientId: cid, clientSecret: csec.isEmpty ? nil : Secret(csec)) }
                                    }
                                }.padding(.top, 4)
                            }
                        }
                        rowProblem(item.error)
                    }
                }
            }
            addBlock(.macAddService, open: $addServiceOpen) {
                HStack(spacing: 8) {
                    MacTextField(prompt: .macServiceAddress, text: $customServiceAddress)
                    Button(AssistantWords.connect.said) {
                        let t = customServiceAddress.trimmingCharacters(in: .whitespacesAndNewlines); guard !t.isEmpty else { return }
                        Task { if await model.addCustomMacMCP(address: t) { customServiceAddress = ""; addServiceOpen = false } }
                    }.buttonStyle(BoxButtonStyle()).disabled(customServiceAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }

    @ViewBuilder private func mailRows(_ mail: [MacMailConnectItem]) -> some View {
        if mail.isEmpty { nothingFound }
        else {
            VStack(spacing: 0) {
                ForEach(mail) { item in
                    MacRow(isLast: item.id == mail.last?.id, spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(item.address).font(.body14).foregroundStyle(Token.ink)
                            if !item.incomingHost.isEmpty { Text(item.incomingHost).font(.small12).foregroundStyle(Token.ink2).lineLimit(1) }
                        }
                    } trail: {
                        switch item.status {
                        case .connected: statePill(.connected, .on); case .connecting, .discovering: ProgressView().controlSize(.mini)
                        case .needsPassword: statePill(.macPasswordNeeded, .you); case .failed: statePill(.macFailed, .you); case .standardOAuth: EmptyView()
                        }
                    } extra: {
                        if item.status == .needsPassword {
                            SecretLine(label: AssistantWords.macMailPassword.said(["address": item.address]), typed: dictBinding($mailPasswords, item.id), button: AssistantWords.connect.said) { submitDictSecret($mailPasswords, item.id) { _ = await model.connectMacMail(item.address, password: $0) } }
                        }
                        rowProblem(item.error)
                    }
                }
            }
        }
    }

    @ViewBuilder private func keyRows(_ keys: [MacDevAuthItem]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if keys.isEmpty { nothingFound }
            else {
                Fine(words: AssistantWords.macDevAuthNote.said).padding(.vertical, 6)
                ForEach(keys) { item in
                    MacRow(isLast: item.id == keys.last?.id, spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(item.label).font(.body14).foregroundStyle(Token.ink)
                            if !item.places.isEmpty { Text(item.places.prefix(3).joined(separator: ", ")).font(.small12).foregroundStyle(Token.ink2).lineLimit(1).truncationMode(.middle) }
                        }
                    } trail: {
                        switch item.status {
                        case .connected: statePill(.connected, .on); case .needsPassphrase: statePill(.macPassphraseNeeded, .you)
                        case .discovered: statePill(.macFound); case .failed: statePill(.macFailed, .you)
                        }
                    } extra: {
                        if item.status == .needsPassphrase {
                            SecretLine(label: AssistantWords.macPassphrase.said, typed: dictBinding($passphrases, item.id), button: AssistantWords.macUnlock.said) { submitDictSecret($passphrases, item.id) { _ = await model.unlockMacDevAuth(item.id, passphrase: $0) } }
                        }
                        if item.status == .failed { rowProblem(item.error) }
                    }
                }
            }
            addBlock(.macAddApiKey, open: $addApiKeyOpen) {
                VStack(alignment: .leading, spacing: 6) {
                    MacTextField(prompt: .macServiceOrigin, text: $customKeyOrigin); MacTextField(prompt: .macUsernameOptional, text: $customKeyUsername)
                    SecretLine(label: AssistantWords.macApiKeyOrToken.said, typed: $customKeySecret, button: AssistantWords.macSaveToVault.said) {
                        let o = customKeyOrigin.trimmingCharacters(in: .whitespacesAndNewlines), u = customKeyUsername.trimmingCharacters(in: .whitespacesAndNewlines), s = customKeySecret.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !o.isEmpty, !s.isEmpty else { return }; customKeySecret = ""
                        Task { if await model.addCustomMacDevAuth(origin: o, username: u, secret: Secret(s)) { customKeyOrigin = ""; customKeyUsername = ""; addApiKeyOpen = false } }
                    }
                }
            }
        }
    }
}

struct MacBringSection: View {
    @Binding var open: MacPart?; @Environment(AssistantModel.self) private var model
    @State private var master = ""; @State private var picksExport = false; @State private var picksFolder = false; @State private var showsAll = false
    private var state: MacContextState { model.macContext }

    var body: some View {
        let projects = state.activeProjects, synced = projects.filter { $0.status == .migrated }.count, vault = state.vaultImport
        VStack(alignment: .leading, spacing: 0) {
            MacSectionHead(name: .macBring, note: .macBringNote)
            MacPartRow(part: .projects, sign: .folder, name: .macProjects,
                       said: synced > 0 ? AssistantWords.macSyncedCount.said(["count": String(synced)]) : (projects.isEmpty ? AssistantWords.none.said : AssistantWords.counted(projects.count, one: .foundOne, many: .foundMany)),
                       open: $open) { projectRows(projects) }
            MacPartRow(part: .passwords, sign: .lock, name: .macPasswords,
                       said: vault.importedCount > 0 ? AssistantWords.macVaultAdded.said(["count": String(vault.importedCount)]) : AssistantWords.none.said,
                       pill: vault.pendingEncryptedLabel != nil ? statePill(.macPasswordNeeded, .you) : nil, isLast: true, open: $open) { passwords(vault) }
        }
        .fileImporter(isPresented: $picksExport, allowedContentTypes: [.json, .commaSeparatedText, .plainText], allowsMultipleSelection: false) { result in
            if case .success(let urls) = result, let url = urls.first {
                let accessed = url.startAccessingSecurityScopedResource(); model.loadMacVaultExportFile(url)
                if accessed { Task { try? await Task.sleep(for: .seconds(2)); url.stopAccessingSecurityScopedResource() } }
            }
        }
    }

    private func projectRows(_ all: [MacProjectItem]) -> some View {
        let shown = showsAll ? all : Array(all.prefix(8))
        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 10) { Fine(words: AssistantWords.macProjectsNote.said); Spacer(minLength: 8); Button(AssistantWords.macChooseFolder.said) { picksFolder = true }.buttonStyle(BoxButtonStyle()) }.padding(.vertical, 6)
            ForEach(shown) { item in
                MacRow(isLast: item.id == shown.last?.id && all.count <= shown.count) {
                    VStack(alignment: .leading, spacing: 2) {
                        Flow(spacing: 6, lineSpacing: 2) { Text(item.name).font(.body14).foregroundStyle(Token.ink); ForEach(item.stack.prefix(2), id: \.self) { Tag(words: $0) } }
                        Flow(spacing: 8, lineSpacing: 2) {
                            if !item.branch.isEmpty { Text(item.branch) }
                            Text(item.remoteURL.isEmpty ? AssistantWords.macLocalFolder.said : item.remoteURL).lineLimit(1).truncationMode(.middle)
                            if item.dirtyFiles > 0 { Text(AssistantWords.macChangedCount.said(["count": String(item.dirtyFiles)])) }
                            if item.cleanFileCount > 0 { Text(AssistantWords.macFilesCount.said(["count": item.cleanFileCount.formatted()])) }
                            if item.cleanBytes > 0 { Text(ByteCountFormatter.string(fromByteCount: Int64(item.cleanBytes), countStyle: .file)) }
                        }.font(.small12).foregroundStyle(Token.ink2)
                    }
                } trail: {
                    switch item.status {
                    case .migrated: HStack(spacing: 8) { statePill(.macSynced, .on); Button(AssistantWords.macSyncAgain.said) { model.migrateMacProject(item.id) }.buttonStyle(LinkStyle()).font(.small125) }
                    case .migrating: HStack(spacing: 8) { ProgressView().controlSize(.mini); Button(AssistantWords.cancel.said) { model.cancelMacProjectSync(item.id) }.buttonStyle(LinkStyle()).font(.small125) }
                    case .discovered: Button(AssistantWords.macSync.said) { model.migrateMacProject(item.id) }.buttonStyle(BoxButtonStyle()).disabled(item.cleanFileCount == 0)
                    case .failed: Button(AssistantWords.tryAgain.said) { model.migrateMacProject(item.id) }.buttonStyle(BoxButtonStyle())
                    }
                } extra: {
                    if let detail = item.detail, !detail.isEmpty {
                        Text(detail).font(.small12).foregroundStyle(item.status == .failed ? Token.you : (item.status == .migrated ? Token.on : Token.ink3)).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if all.count > 8 { Button(showsAll ? AssistantWords.macShowFewer.said : AssistantWords.macShowAll.said(["count": String(all.count)])) { showsAll.toggle() }.buttonStyle(LinkStyle()).font(.small125).padding(.vertical, 8) }
        }.fileImporter(isPresented: $picksFolder, allowedContentTypes: [.folder], allowsMultipleSelection: false) { if case .success(let urls) = $0, let url = urls.first { model.addMacProjectFolder(url) } }
    }

    private func passwords(_ vault: MacVaultImportState) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Fine(words: AssistantWords.macVaultNote.said)
            Flow(spacing: 8, lineSpacing: 8) {
                Button(AssistantWords.macVaultImport.said) { picksExport = true }.buttonStyle(BoxButtonStyle())
                if vault.bwCLIAvailable { Button(AssistantWords.macVaultTool.said) { model.startMacVaultCLIImport() }.buttonStyle(BoxButtonStyle()) }
            }
            if let pending = vault.pendingEncryptedLabel {
                VStack(alignment: .leading, spacing: 6) {
                    Fine(words: AssistantWords.macVaultMasterFor.said(["name": pending]))
                    SecretLine(label: AssistantWords.macVaultMaster.said, typed: $master, button: AssistantWords.macUnlock.said) {
                        let t = master; guard !t.isEmpty else { return }; master = ""; Task { _ = await model.unlockMacVaultImport(masterPassword: Secret(t)) }
                    }
                    Button(AssistantWords.cancel.said) { master = ""; model.clearMacVaultImport() }.buttonStyle(LinkStyle()).font(.small125)
                }
            }
            if !vault.candidates.isEmpty {
                let chosen = vault.candidates.filter(\.selected).count, shown = Array(vault.candidates.prefix(12))
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(vault.sourceLabel).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink)
                            Text(AssistantWords.macVaultSelected.said(["selected": String(chosen), "total": String(vault.candidates.count)])).font(.small12).foregroundStyle(Token.ink2)
                        }
                        Spacer(minLength: 8); Button(AssistantWords.clear.said) { model.clearMacVaultImport() }.buttonStyle(LinkStyle()).font(.small125)
                    }
                    VStack(spacing: 0) {
                        ForEach(shown) { item in
                            MacLine(isLast: item.id == shown.last?.id) {
                                HStack(spacing: 8) {
                                    let binding = Binding(get: { item.selected }, set: { model.toggleMacVaultCandidate(item.id, selected: $0) })
                                    #if os(macOS)
                                    Toggle(item.title, isOn: binding).labelsHidden().toggleStyle(.checkbox)
                                    #else
                                    Toggle(item.title, isOn: binding).labelsHidden().toggleStyle(SwitchLook())
                                    #endif
                                    VStack(alignment: .leading, spacing: 1) {
                                        Flow(spacing: 6, lineSpacing: 2) {
                                            Text(item.title).font(.small125).foregroundStyle(Token.ink).lineLimit(1)
                                            if item.isHighRisk { statePill(.macSensitive, .you) }; if item.hasTOTP { statePill(.macOneTimeCode) }
                                        }
                                        Flow(spacing: 8, lineSpacing: 2) { if !item.username.isEmpty { Text(item.username).lineLimit(1) }; Text(item.origin).lineLimit(1) }.font(.small12).foregroundStyle(Token.ink2)
                                    }
                                    Spacer(minLength: 4)
                                }
                            }
                        }
                    }
                    if vault.candidates.count > shown.count { Fine(words: AssistantWords.moreCount.said(["count": String(vault.candidates.count - shown.count)])) }
                    Button(vault.isImporting ? AssistantWords.macVaultAdding.said : AssistantWords.macVaultAdd.said(["count": String(chosen)])) { model.commitMacVaultImport() }.buttonStyle(BoxButtonStyle(isMain: true)).disabled(vault.isImporting || chosen == 0)
                }
            }
            rowProblem(vault.lastError)
        }.padding(.vertical, 6)
    }
}

struct MacUnderstandsSection: View {
    @Environment(AssistantModel.self) private var model
    var body: some View {
        let read = MacSummary(model.macContext.lifeSummary)
        if !read.profile.isEmpty || !read.groups.isEmpty {
            VStack(alignment: .leading, spacing: 12) {
                Text(AssistantWords.macContextLearnedSummary.said).font(.tilo(14, .semibold)).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                if !read.profile.isEmpty { MarkdownText(text: read.profile).font(.small125).foregroundStyle(Token.ink2).textSelection(.enabled) }
                if !read.groups.isEmpty {
                    HStack(spacing: 8) { Text(AssistantWords.macOpenPoints.said).font(.tilo(13, .semibold, relativeTo: .subheadline)).foregroundStyle(Token.ink); Text(String(read.groups.reduce(0) { $0 + $1.points.count })).font(.small12).monospacedDigit().foregroundStyle(Token.ink3) }
                        .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
                    ForEach(read.groups) { group in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(group.area).font(.tilo(12, .semibold, relativeTo: .caption)).foregroundStyle(Token.ink2)
                            ForEach(group.points) { p in
                                HStack(alignment: .firstTextBaseline, spacing: 8) {
                                    statePill(p.verifies ? .macVerify : .open, p.verifies ? .quiet : .asst)
                                    VStack(alignment: .leading, spacing: 1) {
                                        if let under = p.under { Text(under).font(.tilo(11.5, .semibold, relativeTo: .caption2)).foregroundStyle(Token.ink3) }
                                        Text(p.words).font(.small125).foregroundStyle(Token.ink).fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

struct MacSummary {
    struct Group: Identifiable { let id, area: String; let points: [Point] }
    struct Point: Identifiable { let id: String; let verifies: Bool; let under: String?; let words: String }
    let profile: String; let groups: [Group]; static let marker = "## Open Calls to Action"
    init(_ raw: String) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let range = trimmed.range(of: MacSummary.marker) else { profile = trimmed; groups = []; return }
        profile = trimmed[..<range.lowerBound].trimmingCharacters(in: .whitespacesAndNewlines)
        var found: [Group] = [], area = "", points: [Point] = []
        func close() { guard !points.isEmpty else { return }; found.append(Group(id: "\(found.count):\(area)", area: area, points: points)); points = [] }
        for rawLine in trimmed[range.lowerBound...].split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("### ") { close(); area = String(line.dropFirst(4)).trimmingCharacters(in: .whitespaces); continue }
            guard line.hasPrefix("- ") else { continue }
            var rest = String(line.dropFirst(2)).trimmingCharacters(in: .whitespaces), verifies = false, under: String?
            if rest.hasPrefix("[OPEN] ") { rest = String(rest.dropFirst(7)).trimmingCharacters(in: .whitespaces) }
            else if rest.hasPrefix("[VERIFY] ") { verifies = true; rest = String(rest.dropFirst(9)).trimmingCharacters(in: .whitespaces) }
            if rest.hasPrefix("["), let end = rest.firstIndex(of: "]") {
                let tag = String(rest[rest.index(after: rest.startIndex)..<end]).trimmingCharacters(in: .whitespaces), after = rest[rest.index(after: end)...].trimmingCharacters(in: .whitespaces)
                if !tag.isEmpty, !after.isEmpty { under = tag; rest = after }
            }
            points.append(Point(id: "\(found.count):\(points.count)", verifies: verifies, under: under, words: rest))
        }
        close(); groups = found
    }
}
