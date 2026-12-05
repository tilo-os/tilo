#if os(macOS)
import AssistantCore
import SwiftUI

struct RosterInspectorHeader: View {
    let title: String
    var back: (() -> Void)?
    let close: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            if let back {
                Button(action: back) {
                    HStack(spacing: 3) {
                        RosterIcon("i-cl", size: 14)
                        Text(title).font(.roster(size: 12.5, weight: 500))
                    }
                    .padding(.leading, 5).padding(.trailing, 9).frame(height: 26)
                    .contentShape(Rectangle())
                }
                .foregroundStyle(RosterColor.ink2)
                .keyboardShortcut(.cancelAction)
            } else {
                Text(title).font(.roster(size: 13.5, weight: 600)).accessibilityAddTraits(.isHeader)
            }
            Spacer(minLength: 0)
            Button(action: close) {
                RosterIcon("i-x").frame(width: 28, height: 28).contentShape(Rectangle())
            }
            .foregroundStyle(RosterColor.ink2)
            .accessibilityLabel("Close the panel").help("Close the panel")
            .keyboardShortcut(back == nil ? .cancelAction : nil)
        }
        .buttonStyle(.plain).padding(.leading, back == nil ? 18 : 9).padding(.trailing, 10).frame(height: 52)
    }
}

struct RosterInspectorHeading: View {
    let name: String
    var count: String?
    var top: CGFloat = 16

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(name).font(.roster(size: 11.5, weight: 600))
            if let count { Text(count).font(.roster(size: 11.5, weight: 500)).monospacedDigit() }
        }
        .font(.system(size: 11.5)).tracking(0.115).foregroundStyle(RosterColor.ink3)
        .frame(height: 16).padding(.horizontal, 6).padding(.top, top).padding(.bottom, 5)
        .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
    }
}

struct RosterInspectorFooter<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        VStack(spacing: 0) {
            RosterColor.hairline.frame(height: 1)
            HStack(spacing: 8) { content }
                .buttonStyle(RosterFooterButtonStyle())
                .padding(.top, 10).padding(.horizontal, 12).padding(.bottom, 12)
        }
    }
}

private struct RosterFooterButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: 8, style: .circular)
        configuration.label
            .font(.roster(size: 12.5, weight: 500))
            .foregroundStyle(enabled ? RosterColor.ink : RosterColor.ink3.opacity(0.72))
            .frame(maxWidth: .infinity).frame(height: 30)
            .background(enabled ? (configuration.isPressed ? RosterColor.hover : RosterColor.card) : RosterColor.tile, in: shape)
            .overlay { if enabled { shape.strokeBorder(RosterColor.border, lineWidth: 1) } }
            .contentShape(shape)
    }
}

struct RosterProgressRing: View {
    var fraction: CGFloat
    var size: CGFloat = 12

    var body: some View {
        let stroke = 2.6 * size / 16
        ZStack {
            Circle().stroke(RosterColor.border, lineWidth: stroke)
            if fraction > 0 {
                Circle().trim(from: 0, to: min(fraction, 1))
                    .stroke(style: StrokeStyle(lineWidth: stroke, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
        }
        .frame(width: 11.2 * size / 16, height: 11.2 * size / 16)
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct RosterChecklist: View {
    let steps: [RosterStep]
    var inlineNote = false
    @State private var expanded = false

    private var fold: Bool { inlineNote && steps.count > 8 }
    private var completed: Int { steps.filter { $0.state == .done }.count }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if fold && !expanded {
                if completed > 0 { row(.init("\(completed) done", .done)) }
                let active = steps.filter { $0.state == .working || $0.state == .waiting }
                entries(active)
                entries(Array(steps.lazy.filter { $0.state == .pending }.prefix(2)))
            } else {
                entries(steps)
            }
            if fold {
                Button(expanded ? "Show fewer" : "Show all \(steps.count)") { expanded.toggle() }
                    .buttonStyle(.plain).foregroundStyle(RosterColor.accent)
                    .font(.roster(size: 12.5, weight: 500)).padding(.leading, 25).padding(.vertical, 2)
            }
        }
    }

    private func entries(_ values: [RosterStep]) -> some View {
        ForEach(values.indices, id: \.self) { row(values[$0]) }
    }

    private func row(_ step: RosterStep) -> some View {
        let active = step.state == .working || step.state == .waiting
        let status: String = switch step.state {
        case .done: "Done"
        case .working: "Running"
        case .waiting: "Waiting for you"
        case .pending: "Not started"
        }
        return HStack(alignment: .top, spacing: 7) {
            Group {
                switch step.state {
                case .done: RosterIcon("i-check", size: 14).foregroundStyle(RosterColor.ink3)
                case .working: RosterPresenceMark(.working, size: 13).foregroundStyle(RosterColor.ink)
                case .waiting: RosterPresenceMark(.waiting, size: 13).foregroundStyle(RosterColor.accent)
                case .pending: Circle().strokeBorder(RosterColor.border, lineWidth: 1.5).frame(width: 11, height: 11)
                }
            }.frame(width: 18, height: 18)
            VStack(alignment: .leading, spacing: 0) {
                let name = Text(step.title).font(.roster(size: 13, weight: active ? 500 : 400))
                    .foregroundStyle(active ? RosterColor.ink : RosterColor.ink2)
                if inlineNote, let note = step.note {
                    Text("\(name)  \(Text(note).font(.system(size: 12)).foregroundStyle(RosterColor.ink3))")
                        .frame(minHeight: 18)
                } else {
                    name.frame(minHeight: 18)
                    if let note = step.note {
                        Text(note).font(.system(size: 12)).foregroundStyle(RosterColor.ink3).frame(minHeight: 16)
                    }
                }
            }.fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 1.5)
        .accessibilityElement(children: .combine)
        .accessibilityValue(status)
    }
}

struct RosterInspectorChecklist: View {
    let steps: [RosterStep]
    var body: some View {
        if !steps.isEmpty {
            RosterInspectorHeading(name: "To do", count: "\(steps.filter { $0.state == .done }.count) of \(steps.count)")
            RosterChecklist(steps: steps).padding(.horizontal, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .rosterLandmark("panel.todo").padding(.top, 1)
        }
    }
}

struct RosterInspectorFiles: View {
    let files: [RosterInspectorFile]
    @Environment(AssistantModel.self) private var model

    var body: some View {
        if !files.isEmpty {
            RosterInspectorHeading(name: "Files", count: String(files.count))
            ForEach(files.indices, id: \.self) { index in
                let file = files[index]
                if let live = file.live {
                    Button { model.show(live) } label: { row(file) }.buttonStyle(.plain)
                } else if let url = file.url {
                    Link(destination: url) { row(file) }.buttonStyle(.plain)
                } else { row(file) }
            }
        }
    }

    private func row(_ file: RosterInspectorFile) -> some View {
        HStack(spacing: 10) {
            RosterIcon(file.icon, size: 15).foregroundStyle(RosterColor.ink2)
                .frame(width: 28, height: 28)
                .overlay { RoundedRectangle(cornerRadius: 8, style: .circular).strokeBorder(RosterColor.hairline, lineWidth: 1) }
            VStack(alignment: .leading, spacing: 0) {
                Text(file.title).font(file.monospaced ? .custom("Menlo-Regular", fixedSize: 12) : .system(size: 13))
                    .frame(minHeight: 18)
                if let app = file.app {
                    Text(app).font(.system(size: 12)).foregroundStyle(RosterColor.ink3).frame(height: 19)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
            if file.isLive {
                HStack(spacing: 5) {
                    RosterLiveDot()
                    Text("Live").font(.roster(size: 12, weight: 500))
                }
                .padding(.leading, 7).padding(.trailing, 9).frame(height: 22)
                .foregroundStyle(RosterColor.live).background(RosterColor.liveTint, in: Capsule(style: .circular))
            } else if let kind = file.kind {
                Text(kind).font(.system(size: 12)).foregroundStyle(RosterColor.ink3)
            }
        }
        .padding(.horizontal, 6).padding(.vertical, 4).contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}
#endif
