#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

struct DesktopComposer: View {
    @Bindable var layer: DesktopLayer

    private var placeholder: String {
        if layer.snapshot != nil { return "Ask about this window…" }
        if layer.page == .fresh { return "Start a new chat…" }
        if case .conversation = layer.page { return "Ask a follow-up…" }
        return "Ask Tilo…"
    }

    var body: some View {
        VStack(spacing: 0) {
            if let snapshot = layer.snapshot { attachment(snapshot) }
            if let answer = layer.draft.answers {
                AnsweredLine(answered: answer, drop: { layer.draft.answers = nil })
                    .padding(.horizontal, 16).padding(.top, 12)
            }
            if !layer.draft.files.isEmpty { files }
            VStack(spacing: 4) {
                HStack(spacing: 10) {
                    DesktopTool(label: "Shortcuts", icon: "tilo", side: 36, size: 32) { layer.perform(.shortcuts) }
                    MarkdownField(text: $layer.text, label: placeholder, focus: layer.focusRequest,
                        sent: { layer.page == .fresh ? [] : layer.conversation.items },
                        registerCancelStepping: { _ in }, onSend: layer.submit, desktopPrompt: true)
                        .padding(.horizontal, 2).frame(maxWidth: .infinity, minHeight: 44)
                        .fixedSize(horizontal: false, vertical: true)
                        .id(layer.page == .fresh ? "new" : layer.chat.routeName)
                        .disabled(layer.busy)
                    transport.frame(width: 40, height: 40)
                }
                .frame(minHeight: 50)
                .padding(.leading, 1).padding(.trailing, 3)

                HStack(spacing: 4) {
                    tools.padding(.leading, 1)
                    Spacer(minLength: 0)
                    if layer.offline {
                        Button(action: layer.model.retryConnection) {
                            HStack(spacing: 5) {
                                Text("Offline").desktopType(13, color: DesktopStyle.dim)
                                DesktopIcon("arrow.clockwise", 14)
                            }
                            .padding(.horizontal, 8).frame(height: 32).contentShape(Rectangle())
                        }.buttonStyle(DesktopPress()).fixedSize()
                            .accessibilityLabel("Offline. Retry connection")
                            .help("Reconnect to your workspace. Your draft will stay here.")
                    }
                    DesktopTool(label: "Recent chats", icon: "history") { layer.perform(.recent) }
                    DesktopTool(label: "Live views", icon: "layout-grid") { layer.perform(.live) }
                    DesktopTool(label: "Open Assistant", icon: "max", action: layer.expand)
                }
                .frame(height: 34)
            }
            .padding(.horizontal, 14).padding(.top, 12).padding(.bottom, 10)
        }
    }

    @ViewBuilder private var transport: some View {
        if layer.busy { ProgressView().controlSize(.small) }
        else if !layer.draft.isEmpty {
            DesktopTool(label: "Send", icon: "up", side: 36, size: 19, tone: .primary, action: layer.submit)
                .disabled(!layer.canSubmit || layer.offline)
        } else {
            DesktopTool(label: "Talk to Tilo", icon: "audio-lines", side: 40, size: 21, tone: .primary, action: layer.startVoice)
        }
    }

    @ViewBuilder private var tools: some View {
        if layer.capturing {
            ProgressView().controlSize(.small)
            Text("Capturing window…").desktopType(13, color: RosterColor.ink2)
        } else if layer.snapshot != nil && layer.text.isEmpty {
            pill("Summarize this window", icon: "arrow-up-right", trailing: true) {
                layer.text = "Summarize this window."
                layer.focusRequest += 1
            }
        } else if !layer.text.isEmpty {
            pill("Clear", icon: "x") { layer.text = ""; layer.focusRequest += 1 }
            if layer.snapshot == nil {
                DesktopTool(label: "Use this window", icon: "app-window", side: 32, size: 16, action: layer.capture)
            }
            DesktopTool(label: "Dictate", icon: "audio-lines", side: 32, size: 17, action: layer.startVoice)
        } else if case .conversation = layer.page {
            pill("New chat", icon: "pen") { layer.perform(.newChat) }
            DesktopTool(label: "Use this window", icon: "app-window", side: 32, size: 16, action: layer.capture)
        } else {
            let name = layer.target.map { "Use \($0.application) window" } ?? "Use this window"
            pill(name, icon: "app-window", action: layer.capture)
        }
    }

    private func pill(_ title: String, icon: String, trailing: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if !trailing { DesktopIcon(icon, 16) }
                Text(title).desktopType(13, .medium, color: RosterColor.ink2).lineLimit(1)
                if trailing { DesktopIcon(icon, 14) }
            }
            .foregroundStyle(RosterColor.ink2)
            .padding(.horizontal, 11).frame(height: 32)
            .background(DesktopStyle.wash, in: Capsule())
        }
        .buttonStyle(DesktopPress(radius: 16)).help(title)
    }

    private func attachment(_ image: WindowSnapshot) -> some View {
        HStack(spacing: 12) {
            Button { layer.inspecting = true } label: {
                HStack(spacing: 13) {
                    if let picture = NSImage(data: image.png) {
                        Image(nsImage: picture).resizable().aspectRatio(contentMode: .fill)
                            .frame(width: 86, height: 52).clipShape(RoundedRectangle(cornerRadius: 7))
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(image.title).desktopType(15, .medium).lineLimit(1)
                        Text("\(image.application)  ·  This window only")
                            .desktopType(13, color: DesktopStyle.dim).lineLimit(1)
                    }.desktopStretch()
                }
            }.buttonStyle(DesktopPress()).accessibilityLabel("Inspect \(image.application) window")
            DesktopTool(label: "Remove window", icon: "x", side: 28, size: 15, tone: .muted) {
                layer.cancelCapture(clear: true)
                layer.focusRequest += 1
            }
        }
        .padding(8).frame(height: 68)
        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 12))
        .padding(.horizontal, 14).padding(.top, 14)
    }

    private var files: some View {
        ScrollView(.horizontal) {
            HStack {
                ForEach(layer.draft.files) { file in
                    pill(file.name, icon: "x") {
                        if file.snapshot == nil { file.url.stopAccessingSecurityScopedResource() }
                        layer.draft.files.removeAll { $0.id == file.id }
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
            if !layer.transcript.isEmpty {
                Text(layer.transcript).desktopType(23).lineSpacing(3).lineLimit(3).truncationMode(.head)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 24).padding(.top, 21)
            }
            HStack(spacing: 12) {
                DesktopTool(label: "Cancel dictation", icon: "x", side: 28, size: 15, tone: .muted, action: layer.escape)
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
                            Capsule().fill(RosterColor.ink.opacity(0.56 + 0.44 * amplitude))
                                .frame(width: 3, height: reduceMotion ? 5 : 4 + 39 * amplitude)
                        }
                    }
                    .animation(reduceMotion ? nil : .linear(duration: 0.065), value: layer.levels)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .accessibilityElement(children: .ignore).accessibilityLabel("Listening")
                }
                DesktopTool(label: "Finish dictation", icon: "check", side: 36, size: 19, tone: .primary,
                            action: layer.finishVoice).disabled(layer.voice != .listening)
            }
            .frame(height: 80).padding(.horizontal, 18)
        }
    }
}

struct DesktopCaptureView: View {
    let layer: DesktopLayer
    var body: some View {
        if let failure = layer.captureFailure {
            let denied = failure == .permission
            DesktopHeader(layer: layer, title: denied ? "Window access is off" : "Window unavailable")
            Text(denied ? "Tilo can’t see this window. Allow recording in System Settings or continue without a snapshot." :
                    "Switch to the window you want, then use the window shortcut again. Your draft will stay here.")
                .desktopType(15, color: RosterColor.ink2).lineSpacing(3).fixedSize(horizontal: false, vertical: true)
                .desktopStretch().padding(.horizontal, 22).frame(minHeight: 66)
            HStack(spacing: 8) {
                Spacer()
                DesktopButton("Continue without it", denied ? .plain : .primary) { layer.back() }
                if denied { DesktopButton("Allow access…", .primary, action: layer.allowWindow) }
            }.padding(.horizontal, 16).padding(.top, 4).padding(.bottom, 16)
        } else if let snapshot = layer.snapshot {
            DesktopHeader(layer: layer, title: "\(snapshot.application) window")
            if let picture = NSImage(data: snapshot.png) {
                Image(nsImage: picture).resizable().aspectRatio(contentMode: .fit)
                    .frame(maxWidth: .infinity, maxHeight: 310)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .padding(.horizontal, 18)
            }
            HStack(spacing: 7) {
                DesktopIcon("lock", 14)
                Text("Only this window will be shared with Tilo.").desktopType(14, color: RosterColor.ink2)
            }.desktopStretch().padding(.horizontal, 20).frame(height: 50)
            HStack(spacing: 8) {
                Spacer()
                DesktopButton("Remove") { layer.cancelCapture(clear: true); layer.focusRequest += 1 }
                DesktopButton("Keep window", .primary, action: layer.back)
            }.padding(.horizontal, 18).padding(.bottom, 16)
        }
    }
}
#endif
