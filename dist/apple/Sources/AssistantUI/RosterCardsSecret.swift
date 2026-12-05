#if os(macOS)
import AssistantCore
import SwiftUI

extension EnvironmentValues {
    /// A drawing can show the filled state without creating or handling a secret.
    @Entry public var rosterPicturedPassword = false
    /// An interactive demo can supply an inert credential for a specific request in its own source.
    @Entry public var rosterSampleSecrets: [SecretRequest.ID: Secret] = [:]
}

struct RosterSecretBox: View {
    let request: SecretRequest
    @Binding var typed: String
    let saving: Bool
    let pictured: Bool
    let save: () -> Void
    let fetch: () -> Void
    @Environment(\.rosterPicturedPassword) private var drawing
    @Environment(\.coversSecrets) private var covered
    @Environment(\.rosterSampleSecrets) private var samples
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                RosterCardGlyph("lock")
                Text(request.name).font(.roster(size: 13, weight: 600)).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if case .refused = request.state {} else {
                    HStack(spacing: 5) {
                        RosterIcon("shield", size: 14)
                        Text(AssistantWords.keptInVault.said).font(.system(size: 12))
                    }.foregroundStyle(RosterColor.ink3)
                }
            }
            .frame(minHeight: 18)
            switch request.state {
            case .waiting:
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .top, spacing: 6) { protectedField; actions }
                    VStack(alignment: .leading, spacing: 6) {
                        protectedField
                        Flow(spacing: 6, lineSpacing: 6) { actions }
                    }
                }
                RosterCardParagraph(text: AssistantWords.secretFine.said, fontSize: 11.5, lineHeight: 15, ink: RosterColor.ink3)
            case .kept:
                Settled(words: AssistantWords.secretKept.said)
            case .declined:
                Settled(words: AssistantWords.secretDeclined.said, good: false)
            case .refused(let why):
                Settled(words: why.isEmpty ? AssistantWords.secretDeclined.said : why, good: false)
            }
        }
        .padding(.leading, 14).padding(.trailing, 12).padding(.vertical, 10)
        .rosterCardFrame().rosterLandmark("card.secret")
        .onChange(of: request) { before, after in
            if before.id != after.id || before.name != after.name || before.state != after.state { typed = "" }
        }
    }

    @ViewBuilder private var actions: some View {
        Button(AssistantWords.save.said, action: save)
            .buttonStyle(RosterCardButtonStyle(kind: .primary, picturedActive: showsDots))
            .disabled((typed.isEmpty && (!showsDots || !hasSample)) || saving || covered)
        if let manager = request.manager {
            Button(AssistantWords.getFromManager.said(["manager": manager]), action: fetch)
                .buttonStyle(RosterCardButtonStyle())
                .disabled(saving || covered)
        }
    }

    private var hasSample: Bool { samples[request.id] != nil }
    private var showsDots: Bool { (drawing || pictured || hasSample) && typed.isEmpty && !focused && !covered }

    private var protectedField: some View {
        HStack(spacing: 9) {
            ZStack(alignment: .leading) {
                if !covered {
                    SecureField("", text: $typed)
                        .textFieldStyle(.plain)
                        .font(.system(size: 14, design: .monospaced))
                        .foregroundStyle(RosterColor.ink)
                        .focused($focused)
                        .autocorrectionDisabled()
                        .onSubmit { if !typed.isEmpty { save() } }
                        .accessibilityLabel(AssistantWords.secretField.said(["name": request.name]))
                        .privacySensitive()
                    if showsDots {
                        HStack(spacing: 4) {
                            ForEach(0..<12, id: \.self) { _ in Circle().fill(RosterColor.ink).frame(width: 6, height: 6) }
                        }.allowsHitTesting(false).accessibilityHidden(true)
                    }
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
            RosterIcon("eyeoff", size: 14).foregroundStyle(RosterColor.ink3)
        }
        .padding(.leading, 9).padding(.trailing, 10)
        // Keep the wrap decision independent of the concealed field's contents and visibility.
        .frame(minWidth: 34, idealWidth: 158, maxWidth: .infinity).frame(height: 30)
        .background {
            ZStack {
                RosterColor.field
                if !covered { ProtectedHatch() }
            }.clipShape(RoundedRectangle(cornerRadius: 8, style: .circular))
        }
        .overlay {
            RoundedRectangle(cornerRadius: 8, style: .circular).strokeBorder(focused ? RosterColor.accent : RosterColor.border,
                                                           lineWidth: focused ? 1.5 : 1)
                .allowsHitTesting(false)
        }
    }
}

private struct ProtectedHatch: View {
    var body: some View {
        Canvas { context, size in
            var path = Path()
            let stride = 6 * sqrt(2.0)
            var x = -size.height
            while x <= size.width {
                path.move(to: CGPoint(x: x, y: size.height))
                path.addLine(to: CGPoint(x: x + size.height, y: 0))
                x += stride
            }
            context.stroke(path, with: .color(RosterColor.hatch), lineWidth: 1)
        }.allowsHitTesting(false).accessibilityHidden(true)
    }
}
#endif
