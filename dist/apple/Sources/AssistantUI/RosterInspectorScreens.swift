#if os(macOS)
import AssistantCore
import SwiftUI

struct RosterScreenDock: View {
    let agents: [SubAgent]
    @Environment(AssistantModel.self) private var model
    @Environment(\.rosterInspectorData) private var data
    @Environment(\.wording) private var wording

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            RosterColor.hairline.frame(height: 1)
            VStack(alignment: .leading, spacing: 0) {
                RosterInspectorHeading(name: "On their screens", count: String(agents.count), top: 12)
                if agents.count <= 2 { rows }
                else { ScrollView { LazyVStack(spacing: 0) { rows } }.frame(height: 148) }
            }.padding(.horizontal, 12).padding(.bottom, 10)
        }.rosterLandmark("panel.dock")
    }

    private var rows: some View {
        ForEach(agents) { agent in
            let info = data.agents[agent.id]
            Button {
                model.open(.subAgent(agent.id))
                model.showsPanel = true
            } label: {
                HStack(spacing: 11) {
                    RosterInspectorThumbnail(preview: info?.thumbnail ?? info?.screen, live: agent.live)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(agent.title).font(.system(size: 13)).lineLimit(1).frame(height: 18)
                        HStack(spacing: 5) {
                            RosterTile(RosterChatSummary(agent: agent, conversation: model.conversation(.subAgent(agent.id)), wording: wording).presence, size: .x)
                            if let caption = info?.screenCaption ?? agent.live?.called {
                                Text(caption).font(.system(size: 12)).foregroundStyle(RosterColor.ink3).lineLimit(1)
                            }
                        }.frame(height: 16)
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.horizontal, 6).padding(.vertical, 5).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityElement(children: .combine)
        }
    }
}

private struct RosterInspectorThumbnail: View {
    var preview: RosterScreenPreview?
    var live: LiveThing?
    @Environment(\.liveThingView) private var draw

    var body: some View {
        ZStack(alignment: .topLeading) {
            switch preview {
            case .terminal(let lines):
                RosterColor.term
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(lines.indices, id: \.self) { i in
                        let ink: Color = i == 1 || i == lines.count - 1 ? RosterColor.termInk
                            : (i == lines.count - 2 ? RosterColor.termOk : RosterColor.termDim)
                        Text(lines[i]).font(.custom("Menlo-Regular", fixedSize: 5.5))
                            .foregroundStyle(ink).lineLimit(1).fixedSize().frame(height: 8)
                    }
                }.padding(.horizontal, 8).padding(.vertical, 7)
            case .web:
                RosterBrowserThumbnail()
            case nil:
                if let draw, let live {
                    draw(live).frame(width: 416, height: 256)
                        .scaleEffect(0.25, anchor: .topLeading).allowsHitTesting(false).accessibilityHidden(true)
                } else {
                    RosterColor.paper
                    RosterIcon("i-monitor").foregroundStyle(RosterColor.ink3)
                        .frame(width: 104, height: 64)
                }
            }
        }
        .frame(width: 104, height: 64, alignment: .topLeading)
        .overlay(alignment: .topTrailing) { RosterLiveDot(size: 6).padding(6) }
        .clipShape(RoundedRectangle(cornerRadius: 7, style: .circular))
        .overlay { RoundedRectangle(cornerRadius: 7, style: .circular).inset(by: -0.5).stroke(RosterColor.border, lineWidth: 1) }
        .accessibilityHidden(true)
    }
}

/// A browser overview from the reference presentation. Actual shares mount their own live view.
struct RosterBrowserThumbnail: View {
    var body: some View {
        Canvas { context, size in
            context.scaleBy(x: size.width / 104, y: size.height / 64)
            func box(_ x: Int, _ y: Int, _ width: Int, _ height: Int, _ color: Color) {
                let rect = CGRect(x: x, y: y, width: width, height: height)
                context.fill(Path(roundedRect: rect, cornerRadius: 1.5, style: .circular), with: .color(color))
            }
            box(7, 7, 20, 3, RosterColor.ink3)
            box(58, 7, 10, 3, RosterColor.tile)
            box(71, 7, 10, 3, RosterColor.tile)
            for x in [7, 38, 69] {
                box(x, 17, 27, 40, RosterColor.tile)
                box(x + 4, 22, 12, 3, RosterColor.ink3)
                box(x + 4, 46, 19, 6, RosterColor.accentTint)
            }
        }.background(RosterColor.paper)
    }
}
#endif
