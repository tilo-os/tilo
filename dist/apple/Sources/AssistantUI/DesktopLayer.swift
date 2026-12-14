#if os(macOS)
import AppKit
import AssistantCore
import ImageIO
import Observation
import SwiftUI

/// The menu bar, Spotlight and shortcuts all take the same paths.
public enum DesktopCommand: Int, CaseIterable, Sendable {
    case ask = 1, talk, capture, main, newChat, recent, artifact, live, assistant, updates, shortcuts

    var title: String {
        switch self {
        case .ask: "Ask Tilo"
        case .talk: "Talk to Tilo"
        case .capture: "Use this window"
        case .main: "Assistant chat"
        case .newChat: "New chat"
        case .recent: "Recent chats"
        case .artifact: "Last artifact"
        case .live: "Live views"
        case .assistant: "Open Assistant"
        case .updates: "While you worked"
        case .shortcuts: "Shortcuts"
        }
    }

    var symbol: String {
        switch self {
        case .ask: "message.circle"
        case .talk: "waveform"
        case .capture: "macwindow"
        case .main: "bubble.left"
        case .newChat: "square.and.pencil"
        case .recent: "clock.arrow.circlepath"
        case .artifact: "doc.text"
        case .live: "square.grid.2x2"
        case .assistant: "arrow.up.right"
        case .updates: "bell"
        case .shortcuts: "keyboard"
        }
    }
}

package enum DesktopPage: Equatable {
    case prompt, fresh, shortcuts, recent, live, updates, emptyArtifact
    case notificationSettings, snoozed(DesktopSnooze)
    case conversation(Chat)
    case detail(LiveThing)
    case preview(Attachment, URL, Chat)
    case item(Item.ID, Chat)

    var chat: Chat? {
        switch self {
        case .prompt: .main
        case .conversation(let chat), .item(_, let chat): chat
        case .detail(let thing): thing.chat
        case .snoozed(let receipt): receipt.chat
        case .preview(_, _, let chat): chat
        default: nil
        }
    }

    var hasField: Bool {
        switch self {
        case .prompt, .fresh, .conversation: true
        default: false
        }
    }
}

struct DesktopEntry: Identifiable, Equatable {
    let chat: Chat
    let item: Item
    var id: String { chat.routeName + "/" + item.id.value }
}

@MainActor @Observable
package final class DesktopLayer {
    package enum Voice { case off, starting, listening, finishing }
    let model: AssistantModel
    package var page: DesktopPage = .prompt
    var showing = false
    var target: WindowTarget?
    package let windowContext = DesktopWindowContext()
    let notifications = DesktopNotifications()
    var snapshot: WindowSnapshot?
    private var snapshotOwner: Chat?
    // Keep the full image only for the lifetime of the review. The draft always
    // owns the original PNG, independent of scrolling or zooming.
    private(set) var reviewImage: CGImage?
    package var inspecting = false {
        didSet {
            guard inspecting, let snapshot,
                  let source = CGImageSourceCreateWithData(snapshot.png as CFData, nil) else {
                reviewImage = nil
                return
            }
            reviewImage = CGImageSourceCreateImageAtIndex(source, 0, nil)
        }
    }
    package var captureFailure: WindowSnapshot.Failure?
    var capturing = false
    var busy = false
    var explanation: String?
    var focusRequest = 0
    package var transcript = ""
    package var levels = [Double](repeating: 0, count: 51)
    package var voice: Voice = .off
    var fresh = Draft(text: "")
    var unavailable: Set<DesktopCommand> = []
    var reviewedThrough: Date?
    var quietArrival: Date?
    var reviewedSummary: (left: Date, ids: Set<String>)?
    var hasQuietArrival: Bool { (quietArrival ?? .distantPast) > (reviewedThrough ?? .distantPast) }
    var voiceOnly = false
    var openLetterKeys = false
    var extraControl = false
    @ObservationIgnored var dismissPanel: @MainActor () -> Void = {}
    @ObservationIgnored var openAssistant: @MainActor () -> Void = {}
    @ObservationIgnored var presentLiveWindow: @MainActor (LiveThing) -> Bool = { _ in false }
    @ObservationIgnored var snooze: (@MainActor (Item, Chat, TimeInterval) async throws -> DesktopSnooze)?
    @ObservationIgnored var cancelSnooze: (@MainActor (DesktopSnooze) async throws -> Void)?
    @ObservationIgnored var adjustLetterKeys: @MainActor (Bool) -> Void = { _ in }
    @ObservationIgnored var makeRecording: @MainActor () -> any DesktopRecording = DesktopSpeech.make
    @ObservationIgnored var takeWindow: (WindowTarget) async throws -> WindowSnapshot = WindowSnapshot.capture
    @ObservationIgnored private var path: [DesktopPage] = []
    @ObservationIgnored private var operation: Task<Void, Never>?
    @ObservationIgnored private var captureTask: Task<Void, Never>?
    @ObservationIgnored private var voiceTask: Task<Void, Never>?
    @ObservationIgnored private var recorder: (any DesktopRecording)?
    @ObservationIgnored private var owner: Person?

    package init(model: AssistantModel) {
        self.model = model
        owner = model.person
    }

    var draft: Draft {
        get { page == .fresh ? fresh : (model.drafts[page.chat ?? .main] ?? Draft(text: "")) }
        set {
            if page == .fresh { fresh = newValue }
            else { model.drafts[page.chat ?? .main] = newValue }
        }
    }

    package var text: String {
        get { draft.text }
        set { draft.text = newValue; explanation = nil }
    }

    var canGoBack: Bool { !path.isEmpty }
    var canSubmit: Bool {
        page.hasField && !inspecting && captureFailure == nil && (!draft.isEmpty || snapshot != nil)
            && !capturing && !windowContext.pending && !busy && voice == .off
    }
    var chat: Chat { page.chat ?? .main }
    var conversation: Conversation { model.conversation(chat) }
    var originatingChat: Chat {
        if let thread = page.chat { return thread }
        for previous in path.reversed() {
            if previous == .fresh { return .main }
            if let thread = previous.chat { return thread }
        }
        return .main
    }
    var responding: Bool { conversation.isAnswering || (model.waitsForTurn(chat) && !model.isNotTakenUp(chat)) }
    var setupRequired: Bool { model.person == nil || model.showsSetupFunnel }
    var offline: Bool { model.reach == .unreachable }
    var problem: String? { explanation }

    func followSession() {
        let next = model.person
        if let owner, !owner.continuesSession(with: next) {
            dismiss()
            fresh = Draft(text: "")
            reviewedThrough = nil
            quietArrival = nil
            reviewedSummary = nil
        }
        owner = next
    }

    func begin(_ command: DesktopCommand, target: WindowTarget?, from origin: Chat? = nil) {
        followSession()
        if !showing { self.target = target }
        showing = true
        path = []
        if let origin {
            go(origin == .main && command == .ask ? .prompt : .conversation(origin), remembering: false)
            if command == .ask { return }
        }
        perform(command)
    }

    func perform(_ command: DesktopCommand) {
        switch command {
        case .ask: go(.prompt, remembering: false)
        case .talk: startVoice()
        case .capture:
            returnToDraft()
            capture()
        case .main: go(.conversation(.main))
        case .newChat: go(.fresh)
        case .recent: go(.recent)
        case .live: go(.live)
        case .artifact:
            if model.person != nil, let artifact = latestArtifact { open(artifact, remembering: page != .emptyArtifact) }
            else { go(.emptyArtifact) }
        case .shortcuts: go(.shortcuts)
        case .updates: go(.updates)
        case .assistant: expand()
        }
    }

    /// Picker pages don't own a draft. Continue the conversation that opened
    /// them, including a not-yet-created chat with an attached window.
    private func returnToDraft() {
        guard !page.hasField else { return }
        if let chat = page.chat {
            go(.conversation(chat))
        } else if let index = path.lastIndex(where: \.hasField) {
            let origin = path[index]
            path.removeSubrange(index...)
            go(origin, remembering: false)
        } else {
            go(.prompt, remembering: false)
        }
    }

    func go(_ destination: DesktopPage, remembering: Bool = true) {
        if remembering && destination != page {
            if path.count == 12 { path.removeFirst() }
            path.append(page)
        }
        if destination != page {
            cancelVoice()
            // A trip to Shortcuts or Recent Chats should keep an unsent image.
            // Switching to a different draft must never carry it across.
            cancelCapture(clear: destination.hasField && destination.chat != snapshotOwner)
            cancelOperation()
        }
        explanation = nil
        inspecting = false
        captureFailure = nil
        page = destination
        if case .conversation(let chat) = destination { model.listen(chat) }
        if case .detail(let thing) = destination { model.openedOnDesktop(thing) }
        if page.hasField { focusRequest += 1 }
    }

    func back() {
        if voice != .off && !inspecting { cancelVoice(); return }
        if inspecting || captureFailure != nil {
            inspecting = false
            captureFailure = nil
            focusRequest += 1
        } else if let last = path.popLast() { go(last, remembering: false) }
        else { go(.prompt, remembering: false) }
    }

    func escape() {
        if voice != .off {
            let close = voiceOnly
            cancelVoice()
            if close { dismiss() }
        } else if inspecting || captureFailure != nil { back() }
        else { dismiss() }
    }

    func dismiss() {
        cancelVoice()
        cancelCapture(clear: true)
        cancelOperation()
        target = nil
        showing = false
        explanation = nil
        page = .prompt
        path = []
        dismissPanel()
    }

    func chooseLiveView(_ thing: LiveThing, inWindow: Bool) {
        if inWindow { openInWindow(thing) }
        else { go(.detail(thing)) }
    }

    func openInWindow(_ thing: LiveThing) {
        guard !busy else { return }
        guard presentLiveWindow(thing) else {
            explanation = model.person == nil ? "Connect your workspace to open this app." : "This view can’t open in a window."
            return
        }
        dismiss()
    }

    func expand() {
        guard !busy, !capturing, !windowContext.pending else { return }
        if showing, !page.hasField, page.chat == nil, path.contains(where: \.hasField) { returnToDraft() }
        if page == .fresh && !setupRequired && !offline {
            createThread(sendFirst: false)
            return
        }
        let current = page
        let fromPrompt = showing && current == .prompt
        if current.hasField, let chat = current.chat { transferWindow(to: chat) }
        dismiss()
        switch current {
        case .prompt where fromPrompt: model.putAwayStage(); model.open(.main); model.focusComposer()
        case .item(let id, let chat): model.putAwayStage(); model.show(id, in: chat)
        case .conversation(let chat): model.putAwayStage(); model.open(chat)
        case .detail(let thing): model.show(thing)
        case .preview(_, _, let chat): model.putAwayStage(); model.open(chat)
        default: break
        }
        openAssistant()
    }

    func submit() {
        guard canSubmit else { return }
        if setupRequired { expand(); return }
        if offline { model.retryConnection(); return }
        if page == .fresh { createThread(sendFirst: true) }
        else { send(in: chat) }
    }

    private func createThread(sendFirst: Bool) {
        let title = LiveThing.sanitizedTitle(String(fresh.text.prefix(64)))
        performAsync { [self] in
            let thread = try await model.source.newChat(title: title.isEmpty ? "New chat" : title)
            try Task.checkCancellation()
            guard page == .fresh, owner?.continuesSession(with: model.person) == true else { return }
            model.threads[thread.id] = thread
            let chat = Chat.thread(thread.id)
            model.listen(chat)
            model.drafts[chat] = fresh
            fresh = Draft(text: "")
            if sendFirst { send(in: chat) }
            else {
                transferWindow(to: chat)
                dismiss()
                model.putAwayStage()
                model.open(chat)
                model.focusComposer()
                openAssistant()
            }
        }
    }

    private func transferWindow(to chat: Chat) {
        if let snapshot, page.chat == snapshotOwner {
            var sending = model.drafts[chat] ?? Draft(text: "")
            let name = snapshot.application.replacingOccurrences(of: "/", with: "-")
            sending.files.append(.init(snapshot: snapshot.png, name: "\(name) window.png",
                                       windowContext: windowContext.takeSelection()))
            model.drafts[chat] = sending
        } else { windowContext.clear() }
        snapshot = nil
        snapshotOwner = nil
    }

    private func send(in chat: Chat) {
        transferWindow(to: chat)
        model.dismissProblem()
        model.send(in: chat)
        go(.conversation(chat), remembering: false)
    }

    private func cancelOperation() {
        operation?.cancel()
        operation = nil
        busy = false
    }

    func performAsync(_ body: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        explanation = nil
        busy = true
        operation = Task { [weak self] in
            do { try await body() }
            catch let SourceProblem.refused(words) { if !Task.isCancelled { self?.explanation = words } }
            catch { if !Task.isCancelled { self?.explanation = "Tilo couldn’t complete that. Try again." } }
            guard !Task.isCancelled else { return }
            self?.busy = false
            self?.operation = nil
        }
    }

    func capture() {
        guard !busy, page.hasField else { return }
        cancelCapture(clear: true)
        guard let target else { captureFailure = .unavailable; return }
        capturing = true
        captureTask = Task { [weak self, takeWindow] in
            do {
                let image = try await takeWindow(target)
                guard !Task.isCancelled, self?.target == target else { return }
                self?.stage(image)
            } catch {
                if !Task.isCancelled { self?.captureFailure = error as? WindowSnapshot.Failure ?? .capture }
            }
            if !Task.isCancelled { self?.capturing = false }
        }
    }

    package func stage(_ image: WindowSnapshot) {
        snapshotOwner = page.chat
        snapshot = image
        windowContext.attach(image)
        focusRequest += 1
    }

    func cancelCapture(clear: Bool) {
        captureTask?.cancel()
        captureTask = nil
        capturing = false
        captureFailure = nil
        inspecting = false
        if clear { windowContext.clear(); snapshot = nil; snapshotOwner = nil }
    }

    func allowWindow() {
        if CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() {
            if showing { capture() }
        } else if let settings = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") {
            NSWorkspace.shared.open(settings)
        }
    }

    func startVoice() {
        guard voice == .off, !busy else { return }
        returnToDraft()
        explanation = nil
        voice = .starting
        transcript = ""
        let input = makeRecording()
        recorder = input
        input.heard = { [weak self] words in self?.transcript = words }
        input.level = { [weak self] value in
            guard let self, self.voice == .listening else { return }
            self.levels.removeFirst()
            self.levels.append(value)
        }
        input.ended = { [weak self] in self?.finishVoice() }
        voiceTask = Task { [weak self] in
            do {
                try await input.start()
                guard !Task.isCancelled else { input.cancel(); return }
                self?.voice = .listening
            } catch {
                input.cancel()
                guard !Task.isCancelled else { return }
                self?.cancelVoice()
                self?.explanation = DesktopSpeech.message(for: error)
            }
        }
    }

    func finishVoice() {
        if voice == .starting {
            cancelVoice()
            explanation = "Hold the shortcut until the microphone is ready, then speak."
            return
        }
        guard voice == .listening, let recorder else { return }
        voice = .finishing
        voiceTask = Task { [weak self] in
            do {
                let words = try await recorder.finish().trimmingCharacters(in: .whitespacesAndNewlines)
                guard let self, !Task.isCancelled else { return }
                self.cancelVoice()
                if words.isEmpty { self.explanation = "I didn’t hear anything. Try again." }
                else {
                    let before = self.text
                    self.text = before + (before.isEmpty || before.last?.isWhitespace == true ? "" : " ") + words
                }
                self.focusRequest += 1
            } catch {
                guard !Task.isCancelled else { return }
                self?.cancelVoice()
                self?.explanation = DesktopSpeech.message(for: error)
            }
        }
    }

    func cancelVoice() {
        voiceTask?.cancel()
        voiceTask = nil
        recorder?.heard = { _ in }
        recorder?.level = { _ in }
        recorder?.ended = {}
        recorder?.cancel()
        recorder = nil
        voice = .off
        voiceOnly = false
        levels = [Double](repeating: 0, count: 51)
        transcript = ""
    }
}
#endif
