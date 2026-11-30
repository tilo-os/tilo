import AssistantCore
import CoreImage.CIFilterBuiltins
import SwiftUI
#if os(iOS)
import MessageUI
import UIKit
#else
import AppKit
#endif

private struct IMessageNotice: View {
    let text: String; var fullWidth = true
    var body: some View {
        Text(text).font(.small125).foregroundStyle(Token.you).padding(.horizontal, 12).padding(.vertical, 8)
            .frame(maxWidth: fullWidth ? .infinity : nil, alignment: .leading).background(Token.youTint, in: RoundedRectangle(cornerRadius: Measure.rowRadius))
    }
}

struct IMessageSetupSheet: View {
    @Environment(AssistantModel.self) private var model; @Environment(\.dismiss) private var dismiss; @Environment(\.openURL) private var openURL
    @State private var copied = false
    #if os(iOS)
    @State private var showingComposer = false
    #endif
    private var state: Supervision.IMessage { model.supervision.iMessage ?? Supervision.IMessage() }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            SheetTitleBar(title: AssistantWords.iMessage.said) { dismiss() }
            if let p = model.iMessageProblem { IMessageNotice(text: p) }
            if state.isConnected, let phone = state.connectedPhone { connectedBody(phone: phone) } else { pairingBody }
            Spacer(minLength: 0)
        }.padding(20)
        #if os(macOS)
        .frame(minWidth: 380, idealWidth: 440, minHeight: 360)
        #endif
        .background(Token.content)
        .task(id: state.isConnected) {
            while !Task.isCancelled && !state.isConnected {
                try? await Task.sleep(for: .milliseconds(2500)); guard !Task.isCancelled else { return }
                await model.refreshIMessage(); if model.supervision.iMessage?.isConnected == true { return }
            }
        }
        #if os(iOS)
        .sheet(isPresented: $showingComposer) {
            if let number = state.assistantNumber, let pending = state.pending { NativeMessageComposer(recipient: number, body: pending.messageBody) { showingComposer = false; Task { await model.refreshIMessage() } } }
        }
        #endif
    }

    private func connectedBody(phone: String) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) { Circle().fill(Token.on).frame(width: 9, height: 9); Text(AssistantWords.connected.said).font(.tilo(14, .semibold)).foregroundStyle(Token.on) }
                .padding(.horizontal, 10).padding(.vertical, 5).background(Token.onTint, in: Capsule())
            VStack(alignment: .leading, spacing: 4) {
                Text(IMessageFormatting.displayPhone(phone)).font(.tilo(18, .semibold)).foregroundStyle(Token.ink)
                Text(AssistantWords.iMessageConnectedLead.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
            }
            if state.optedOut { IMessageNotice(text: AssistantWords.iMessageOptedOut.said, fullWidth: false) }
            HStack(spacing: 10) {
                if let n = state.assistantNumber, let url = URL(string: "sms:\(n)") { Button(AssistantWords.openMessages.said) { openURL(url) }.buttonStyle(BoxButtonStyle(isMain: true)) }
                Button(AssistantWords.disconnect.said) { model.disconnectIMessage() }.buttonStyle(BoxButtonStyle()).disabled(model.isWorkingIMessage)
            }.padding(.top, 4)
            if let n = state.assistantNumber { Fine(words: "Assistant number: \(IMessageFormatting.displayPhone(n))") }
        }
    }

    @ViewBuilder private var pairingBody: some View {
        if let pending = state.pending, let number = state.assistantNumber {
            VStack(alignment: .leading, spacing: 14) {
                #if os(iOS)
                Text(AssistantWords.iMessageLead.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                Button { if MFMessageComposeViewController.canSendText() { showingComposer = true } else if let url = URL(string: pending.smsURL) { openURL(url) } } label: {
                    Text(AssistantWords.sendInMessages.said).frame(maxWidth: .infinity)
                }.buttonStyle(BoxButtonStyle(isMain: true))
                #else
                Text(AssistantWords.iMessageMacLead.said).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
                if let qr = IMessageQRCode.image(for: pending.smsURL) {
                    VStack(spacing: 8) {
                        Image(nsImage: qr).interpolation(.none).resizable().frame(width: 176, height: 176).padding(10)
                            .background(Color.white, in: RoundedRectangle(cornerRadius: 12)).overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(Token.line, lineWidth: 1) }
                        Text(AssistantWords.iMessageScanHint.said).font(.small12).foregroundStyle(Token.ink2)
                    }.frame(maxWidth: .infinity).padding(.vertical, 4)
                }
                HStack(spacing: 10) {
                    if let url = URL(string: pending.smsURL) { Button(AssistantWords.openMessages.said) { openURL(url) }.buttonStyle(BoxButtonStyle(isMain: true)) }
                    Button(copied ? AssistantWords.copied.said : AssistantWords.copyMessage.said) { copyToPasteboard(pending.messageBody) }.buttonStyle(BoxButtonStyle())
                }
                #endif
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text(AssistantWords.waitingForText.said).font(.small125).foregroundStyle(Token.ink2) }.padding(.top, 2)
                Fine(words: AssistantWords.iMessageOrText.said(["body": pending.messageBody, "number": IMessageFormatting.displayPhone(number)]))
            }
        } else { HStack(spacing: 10) { ProgressView().controlSize(.small); Text(AssistantWords.waitingForText.said).font(.body14).foregroundStyle(Token.ink2) }.padding(.vertical, 12) }
    }

    private func copyToPasteboard(_ text: String) {
        #if os(macOS)
        model.pasteboard.clearContents(); model.pasteboard.setString(text, forType: .string)
        #else
        model.pasteboard.string = text
        #endif
        copied = true; Task { try? await Task.sleep(for: .seconds(2)); copied = false }
    }
}

struct IMessageClaimSheet: View {
    let claim: IMessageClaim; @Environment(AssistantModel.self) private var model
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            SheetTitleBar(title: AssistantWords.iMessageClaimTitle.said) { model.iMessageClaim = nil }
            Text(AssistantWords.iMessageClaimBody.said(["phone": IMessageFormatting.displayPhone(claim.phoneNumber)])).font(.body14).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
            if let p = model.iMessageProblem { IMessageNotice(text: p) }
            HStack(spacing: 10) {
                Button(AssistantWords.cancel.said) { model.iMessageClaim = nil }.buttonStyle(BoxButtonStyle()).disabled(model.isWorkingIMessage)
                Button(AssistantWords.connect.said) { model.confirmIMessageClaim() }.buttonStyle(BoxButtonStyle(isMain: true)).disabled(model.isWorkingIMessage)
            }.padding(.top, 4)
            Spacer(minLength: 0)
        }.padding(20)
        #if os(macOS)
        .frame(minWidth: 360, idealWidth: 420, minHeight: 200)
        #endif
        .background(Token.content)
    }
}

enum IMessageFormatting {
    static func displayPhone(_ raw: String) -> String {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines); guard t.hasPrefix("+1"), t.count == 12 else { return t }
        let d = t.dropFirst(2); return "+1 (\(d.prefix(3))) \(d.dropFirst(3).prefix(3))-\(d.suffix(4))"
    }
}

#if os(macOS)
private enum IMessageQRCode {
    static func image(for text: String) -> NSImage? {
        let f = CIFilter.qrCodeGenerator(); f.message = Data(text.utf8); f.correctionLevel = "M"
        guard let out = f.outputImage else { return nil }; let s = out.transformed(by: CGAffineTransform(scaleX: 8, y: 8))
        return CIContext().createCGImage(s, from: s.extent).map { NSImage(cgImage: $0, size: NSSize(width: s.extent.width, height: s.extent.height)) }
    }
}
#else
private struct NativeMessageComposer: UIViewControllerRepresentable {
    let recipient, body: String; let onFinish: @MainActor () -> Void
    func makeCoordinator() -> Coordinator { Coordinator(onFinish: onFinish) }
    func makeUIViewController(context: Context) -> MFMessageComposeViewController {
        let c = MFMessageComposeViewController(); c.messageComposeDelegate = context.coordinator; c.recipients = [recipient]; c.body = body; return c
    }
    func updateUIViewController(_ uiViewController: MFMessageComposeViewController, context: Context) {}
    final class Coordinator: NSObject, MFMessageComposeViewControllerDelegate {
        let onFinish: @MainActor () -> Void; init(onFinish: @escaping @MainActor () -> Void) { self.onFinish = onFinish }
        nonisolated func messageComposeViewController(_ controller: MFMessageComposeViewController, didFinishWith result: MessageComposeResult) { let f = onFinish; Task { @MainActor in f() } }
    }
}
#endif
