#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

struct DesktopComposer: View {
    @Bindable var layer: DesktopLayer
    @State private var overTools = false
    private enum ExtraTool { case capture, dictate }
    @FocusState private var focusedTool: ExtraTool?
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver

    private var showExtraTools: Bool { overTools || focusedTool != nil || voiceOver }

    private var placeholder: String {
        if let review = layer.handoff {
            if review.question != nil || review.answer?.next.kind == "ask" { return "Your answer…" }
            return review.answer == nil ? "Add a detail if you like…" : "Clarify or correct the goal…"
        }
        if layer.snapshot != nil { return "Ask about this window…" }
        if let topic = layer.draft.liveTopic { return "Ask about " + String(topic.called.prefix(28)) + "…" }
        if layer.page == .fresh { return "Start a new chat…" }
        if case .conversation = layer.page { return "Ask a follow-up…" }
        return "Ask Tilo…"
    }

    var body: some View {
        VStack(spacing: 0) {
            if let snapshot = layer.snapshot, !showingTask { DesktopWindowTile(layer: layer, image: snapshot) }
            if let review = layer.handoff { DesktopHandoffView(layer: layer, review: review) }
            if layer.handoff == nil, let answer = layer.draft.answers {
                AnsweredLine(answered: answer, drop: { layer.draft.answers = nil })
                    .padding(.horizontal, 16).padding(.top, 12)
            }
            if layer.handoff == nil, !layer.draft.files.isEmpty { files }
            if layer.handoff == nil, layer.draft.liveTopic != nil || !layer.draft.reviewedWindows.isEmpty {
                WindowDraftReview(draft: $layer.draft).desktopStretch().padding(.horizontal, 17)
            }
            VStack(spacing: 4) {
                if !showingTask {
                    HStack(spacing: 10) {
                        DesktopTool(label: "Shortcuts", icon: "tilo", side: 36, size: 32) { layer.perform(.shortcuts) }
                        MarkdownField(text: $layer.text, label: placeholder, focus: layer.focusRequest,
                            sent: { layer.page == .fresh || layer.handoff != nil ? [] : layer.conversation.items },
                            registerCancelStepping: { _ in }, onSend: layer.submit, desktopPrompt: true)
                            .padding(.horizontal, 2).frame(maxWidth: .infinity, minHeight: 44)
                            // TextKit's empty line and typed baseline differ by one point.
                            .offset(y: layer.text.isEmpty ? -2 : -3)
                            .fixedSize(horizontal: false, vertical: true)
                            .id(layer.handoff?.id.uuidString ?? (layer.page == .fresh ? "new" : layer.chat.routeName))
                            .disabled(layer.busy)
                        transport.frame(height: 40)
                    }
                    .frame(minHeight: 50)
                    .padding(.leading, 1).padding(.trailing, 3)
                }

                HStack(spacing: 4) {
                    tools.padding(.leading, 1)
                    Spacer(minLength: 0)
                    DesktopTool(label: "Recent chats", icon: "history") { layer.perform(.recent) }
                    DesktopTool(label: "Live views", icon: "layout-grid") { layer.perform(.live) }
                    DesktopTool(label: "Open Assistant", icon: "max", action: layer.expand)
                        .disabled(layer.capturing || layer.windowContext.pending || layer.busy)
                }
                .frame(height: 34).contentShape(Rectangle())
                .onHover { overTools = $0 }
            }
            .padding(.horizontal, 14).padding(.top, 12).padding(.bottom, 10)
        }
    }

    private var showingTask: Bool { layer.handoff?.assignment != nil || layer.handoff?.receipt != nil }

    @ViewBuilder private var transport: some View {
        if let review = layer.handoff, review.assessing || review.verifying {
            DesktopTool(label: "Stop checking", icon: "stop.fill", side: 34, tone: .muted, action: review.stopChecking)
        } else if layer.busy { ProgressView().controlSize(.small) }
        else if layer.handoff != nil {
            DesktopTool(label: "Dictate", icon: "audio-lines", side: 36, action: layer.startVoice)
        }
        else if !layer.draft.isEmpty {
            DesktopTool(label: layer.offline ? "Retry connection" : "Send",
                        icon: "up", side: 36, size: 19, tone: .primary, action: layer.submit)
                .disabled(!layer.canSubmit)
        } else {
            DesktopTool(label: "Talk to Tilo", icon: "audio-lines", side: 40, size: 21, tone: .primary, action: layer.startVoice)
        }
    }

    @ViewBuilder private var tools: some View {
        if layer.capturing {
            ProgressView().controlSize(.small)
            Text("Capturing window…").desktopType(13, color: RosterColor.ink2)
        } else if let review = layer.handoff {
            if review.assessing || review.verifying {
                ProgressView().controlSize(.small)
                Text(showingTask ? "Checking Tasks…" : review.verifying ? "Checking source…" : "Checking your work…")
                    .desktopType(13, color: RosterColor.ink2)
                if showingTask { transport }
            } else if review.assignment == nil && (review.answer != nil || review.receipt != nil) {
                pill("Review again", icon: "arrow.counterclockwise") {
                    review.cancelWork()
                    layer.focusRequest += 1
                }
            } else if !showingTask {
                DesktopButton("Continue my work ↵", .primary, action: layer.submit)
                    .disabled(!layer.canSubmit)
                    .help("Use only the sources shown here. Nothing is sent to another person.")
            }
        } else if layer.snapshot != nil && layer.text.isEmpty {
            pill("Summarize this window", icon: "arrow-up-right", trailing: true) {
                layer.text = "Summarize this window."
                layer.focusRequest += 1
            }
        } else if !layer.text.isEmpty {
            pill("Clear", icon: "x", plain: true) {
                layer.text = ""
                layer.focusRequest += 1
            }
            HStack(spacing: 4) {
                if layer.snapshot == nil {
                    DesktopTool(label: "Use this window", icon: "app-window", side: 32, size: 16, action: layer.capture)
                        .focused($focusedTool, equals: .capture)
                }
                DesktopTool(label: "Dictate", icon: "audio-lines", side: 32, size: 18, action: layer.startVoice)
                    .focused($focusedTool, equals: .dictate)
            }
            .opacity(showExtraTools ? 1 : 0)
        } else if case .conversation = layer.page {
            pill("New chat", icon: "pen", plain: true) { layer.perform(.newChat) }
            DesktopTool(label: "Use this window", icon: "app-window", side: 32, size: 16, action: layer.capture)
                .focused($focusedTool, equals: .capture).opacity(showExtraTools ? 1 : 0)
        } else {
            let name = layer.target.map { "Use \($0.application) window" } ?? "Use this window"
            pill(name, icon: "app-window", action: layer.capture)
        }
    }

    private func pill(_ title: String, icon: String, trailing: Bool = false, plain: Bool = false,
                      action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: trailing || plain ? 7 : 8) {
                if !trailing { DesktopIcon(icon, icon == "x" ? 15 : 16) }
                Text(title).desktopType(13, .medium, color: RosterColor.ink2).lineLimit(1)
                if trailing { DesktopIcon(icon, 14) }
            }
            .foregroundStyle(RosterColor.ink2)
            .padding(.horizontal, trailing ? 12 : plain ? 10 : 11).frame(height: 32)
            .background(plain ? .clear : DesktopStyle.wash, in: Capsule())
        }
        .buttonStyle(DesktopPress(radius: 16)).help(title)
    }

    private var files: some View {
        ScrollView(.horizontal) {
            HStack {
                ForEach(layer.draft.files) { file in
                    pill(file.name, icon: "x") {
                        if file.snapshot == nil { file.url.stopAccessingSecurityScopedResource() }
                        layer.draft.removeFile(file)
                    }.accessibilityLabel("Remove \(file.name)")
                }
            }
        }.scrollIndicators(.hidden).frame(height: 34).padding(.horizontal, 16).padding(.top, 10)
    }
}

struct DesktopVoiceView: View {
    let layer: DesktopLayer
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            if let snapshot = layer.snapshot, !layer.inspecting {
                DesktopWindowTile(layer: layer, image: snapshot)
            }
            if !layer.transcript.isEmpty, !layer.inspecting {
                Text(layer.transcript).desktopType(23, .medium).lineLimit(3).truncationMode(.head)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 24).padding(.top, layer.snapshot == nil ? 21 : 16)
            }
            HStack(spacing: 12) {
                DesktopTool(label: "Cancel dictation", icon: "x", side: 28, size: 16, tone: .muted, action: layer.escape)
                if layer.voice == .finishing || layer.voice == .starting {
                    HStack(spacing: 10) {
                        ProgressView().controlSize(.small)
                        Text(layer.voice == .finishing ? "Transcribing…" : "Starting microphone…")
                            .desktopType(14, color: RosterColor.ink2)
                    }.frame(maxWidth: .infinity)
                } else {
                    HStack(spacing: 3) {
                        ForEach(layer.levels.indices, id: \.self) { i in
                            let amplitude = min(max(layer.levels[i], 0), 1)
                            let height = reduceMotion ? 5 : 4 + 39 * amplitude
                            Capsule().fill(RosterColor.ink.opacity(0.38 + 0.62 * min(1, height / 14)))
                                .frame(width: 3, height: height)
                        }
                    }
                    .animation(reduceMotion ? nil : .linear(duration: 0.065), value: layer.levels)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .accessibilityElement(children: .ignore).accessibilityLabel("Listening")
                }
                DesktopTool(label: "Finish dictation", icon: "check", side: 36, size: 19, tone: .primary,
                            action: layer.finishVoice).disabled(layer.voice != .listening)
            }
            .frame(height: layer.inspecting ? 60 : 80).padding(.horizontal, 18)
        }
    }
}

struct DesktopCaptureView: View {
    let layer: DesktopLayer

    private func message(_ failure: WindowSnapshot.Failure) -> (title: String, detail: String) {
        switch failure {
        case .permission:
            return ("Window access is off",
                    "Allow Accessibility for text or Screen Recording for images. Then return to your app and use the shortcut again.")
        case .confirmWindow:
            let app = layer.target?.application ?? "This app"
            return ("Is this a regular window?",
                    "\(app) can open web pages. Tilo can’t tell if this window is private. Confirm only if it’s a regular window. This choice applies once.")
        case .protected:
            return ("Protected window", "This window stays private. Choose a safe excerpt or start from your workspace.")
        case .unavailable, .capture:
            return ("Window unavailable", "Return to the window and use the shortcut again, or continue without it.")
        }
    }

    var body: some View {
        if let failure = layer.captureFailure {
            let explanation = message(failure)
            DesktopHeader(layer: layer, title: explanation.title)
            Text(verbatim: explanation.detail)
                .desktopType(15, color: RosterColor.ink2).fixedSize(horizontal: false, vertical: true)
                .desktopStretch().padding(.horizontal, 22).padding(.top, 4).padding(.bottom, 18)
                .frame(minHeight: 66, alignment: .top)
            if let problem = layer.problem {
                Text(problem).desktopType(13, color: DesktopStyle.dim).desktopStretch().padding(.horizontal, 22)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    if failure == .permission || failure == .confirmWindow {
                        DesktopTool(label: "Paste text", icon: "doc.on.clipboard", action: layer.usePastedContext)
                        DesktopTool(label: "Recent work", icon: "history") { layer.withoutWindow(recent: true) }
                    }
                    Spacer(minLength: 0)
                    access(failure)
                }
                VStack(alignment: .trailing, spacing: 8) {
                    if failure == .permission || failure == .confirmWindow {
                        HStack(spacing: 8) { alternatives }
                    }
                    access(failure)
                }
            }
            .padding(.horizontal, 18).padding(.top, 4).padding(.bottom, 16)
        }
    }

    @ViewBuilder private func access(_ failure: WindowSnapshot.Failure) -> some View {
        DesktopButton("Continue without it") { layer.withoutWindow(recent: false) }
        switch failure {
        case .permission:
            DesktopButton("Allow text…", .secondary, action: layer.windowContext.allow)
            DesktopButton("Allow images…", .secondary, action: layer.allowImages)
        case .confirmWindow:
            DesktopButton("Review non-private window", .primary, action: layer.confirmRegularWindow)
        case .unavailable, .capture, .protected:
            alternatives
        }
    }

    @ViewBuilder private var alternatives: some View {
        DesktopButton("Paste text", .secondary, action: layer.usePastedContext)
        DesktopButton("Recent work", .primary) { layer.withoutWindow(recent: true) }
    }
}
#endif
