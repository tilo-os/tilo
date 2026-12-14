#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
import AssistantUI
import SwiftUI

@MainActor
enum RosterScenes {
    static let size = CGSize(width: 1440, height: 900)

    /// The demo never shares session snapshots, attachments or vault contents with the installed app.
    static func temporaryDirectory() throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("TiloRoster-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return directory
    }

    static func view(_ scene: RosterDrawing, scratch: URL, pictured: Bool) async throws -> AnyView {
        var content = scene.content
        var sheet = scratch.appendingPathComponent("October metrics.sheet.csv")
        try "Metric,October\r\nClinics,41\r\nPrevious clinics,36\r\nNet revenue retention,104%\r\n".write(to: sheet, atomically: true, encoding: .utf8)
        // Keep the named workspace attachment and let Quick Look recognize its local CSV export.
        var values = URLResourceValues()
        values.hasHiddenExtension = true
        try sheet.setResourceValues(values)
        content.files["october-metrics"] = sheet
        if !pictured { content.didInteract = RosterInteractions.handle }
        let model = AssistantModel(source: MemorySource(content, now: { scene.now }), snapshots: SnapshotCache(file: scratch.appendingPathComponent("\(scene.rawValue)-snapshot.json")))
        await model.prime()
        model.open(scene == .usage ? .subAgent("usage-drop") : .main)
        model.showsPanel = true
        if scene == .board {
            model.openedTask.open("board-update")
            let contract = scratch.appendingPathComponent("alder-contract.pdf")
            let label = NSTextField(labelWithString: "alder-contract.pdf")
            label.frame = NSRect(x: 0, y: 0, width: 420, height: 48)
            try label.dataWithPDF(inside: label.bounds).write(to: contract)
            model.drafts[.main] = Draft(text: "**Tomorrow** before the Alder call:\n1. pull the churn numbers\n2. check `billing#retry` is live", files: [.init(url: contract)])
        }
        model.start()
        return AnyView(MacWindow()
            .environment(model)
            .environment(\.wording, Wording(locale: Drawing.locale, calendar: Drawing.calendar, now: scene.now))
            .environment(\.locale, Drawing.locale)
            .environment(\.calendar, Drawing.calendar)
            .environment(\.rosterInspectorData, inspector)
            .environment(\.rosterPicturedWindow, pictured)
            .environment(\.rosterDesktop, pictured ? DesktopActions { _, _ in } : nil)
            .environment(\.rosterPicturedPassword, pictured && scene == .board)
            .environment(\.rosterSampleSecrets, !pictured && scene == .board ? ["metrics": Secret(String(repeating: "•", count: 12))] : [:])
            .modifier(RosterHoverPose(scene: scene, pictured: pictured))
            .task {
                guard scene == .board else { return }
                await Task.yield()
                model.focusComposer()
            })
    }

    static func screen(_ scene: RosterDrawing, scheme: ColorScheme, scratch: URL) async throws -> Screen {
        let root = try await view(scene, scratch: scratch, pictured: true)
        return Screen(name: scene.windowID, size: size, view: AnyView(root.environment(\.colorScheme, scheme)))
    }

    static func draw(to folder: URL, check: Bool, scale: CGFloat) async throws -> Bool {
        let scratch = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: scratch) }
        var passed = true
        for scheme in [ColorScheme.light, .dark] {
            for scene in RosterDrawing.allCases {
                let screen = try await screen(scene, scheme: scheme, scratch: scratch)
                let name = "\(scene.windowID)-\(scheme == .dark ? "dark" : "light")"
                let layout = RosterLayoutCheck()
                let view = check ? AnyView(layout.observing(screen.view)) : screen.view
                let inspect: ((NSView) -> Void)?
                if check { inspect = { host in layout.readContents(host) } } else { inspect = nil }
                guard let png = await MacPicture.png(of: view, size: size, scheme: scheme, scale: scale, inspect: inspect) else {
                    FileHandle.standardError.write(Data("Could not draw \(name)\n".utf8))
                    passed = false
                    continue
                }
                try png.write(to: folder.appendingPathComponent("\(name).png"))
                print("drew \(name).png")
                if check {
                    do {
                        try layout.verify(scene.windowID, report: folder.appendingPathComponent("\(name).json"))
                    } catch {
                        FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
                        passed = false
                    }
                }
            }
        }
        return passed
    }

    private static let inspector: RosterInspectorData = {
        let investigation: [RosterStep] = [
            .init("List the deploys since Monday", .done), .init("Compare event counts per build", .done),
            .init("Check Tuesday's sign-in change", .done), .init("Reproduce on Safari", .done),
            .init("Run the full tests", .working), .init("Report to the assistant", .pending),
        ]
        let board = RosterTaskInfo(startedByLine: "Started 9:52 by you", workers: [.main, .subAgent("board-writer")], steps: [
            .init("Read last month's update", .done), .init("Pull October numbers from the metrics sheet", .done),
            .init("Write the draft", .working, note: "Writer is on section 2 of 4"),
            .init("Check every number against the sheet", .pending), .init("Hand it to you for review", .pending),
        ], files: [
            .init("Board update, November", app: "Writer", live: RosterDrawing.document, isLive: true),
            .init("October metrics", icon: "i-sheet", app: "Sheets"),
        ], activity: [
            .init("9:52", "You asked for the draft"), .init("9:52", "Assistant started Writer"),
            .init("9:53", "Assistant read last month's update"), .init("9:55", "Assistant pulled 14 numbers from October metrics"),
        ])
        let coder = RosterAgentInfo(
            hostLabel: "Runs on the cloud machine", modelName: "Claude Opus 5.5", folder: "harbor-app, a working copy",
            canRead: "its job, this conversation, the harbor-app repository", cannotRead: "the main chat",
            steps: investigation, files: [
                .init("fix/safari-session", icon: "i-branch", kind: "branch", monospaced: true),
                .init("Pull request 482", icon: "i-pr2"), .init("session-drop.md", kind: "notes", monospaced: true),
            ], usage: ["31 min", "212k tokens", "0.84 $"], screen: .terminal([
                "$ npm test -- --build 4813", "PASS auth/session.safari.test.ts", "PASS auth/session.restore.test.ts",
                "PASS events/per-build.test.ts", "RUNS booking/calendar.test.ts", "", "148 passed · 64 to go", "▍",
            ]), screenCaption: "Terminal · harbor-app", thumbnail: .terminal([
                "$ compare --events --per-build", "build   events", "4810    22 410", "4811    22 386", "4812    18 204", "▍",
            ]))
        return RosterInspectorData(tasks: [
            "board-update": board, "usage": .init(workers: [.subAgent("usage-drop")], steps: investigation),
            "pricing": .init(workers: [.subAgent("pricing")], completedSteps: 2, totalSteps: 5),
        ], agents: ["usage-drop": coder, "pricing": .init(screen: .web, screenCaption: "Browser · 3 pages")])
    }()
}
/// The source pictures catch a particular hover. The first pointer movement in the demo returns
/// that state to the window's own hover tracking.
private struct RosterHoverPose: ViewModifier {
    let scene: RosterDrawing
    let pictured: Bool
    @State private var initial = true
    @State private var firstPosition: CGPoint?

    func body(content: Content) -> some View {
        let drawsHover = pictured || initial
        let root = content
            .environment(\.rosterHoveredPiece, drawsHover && scene == .main ? "dima" : nil)
            .environment(\.rosterHoveredAgent, drawsHover && scene == .board ? "board-writer" : nil)
        if pictured || scene == .usage {
            root
        } else {
            root.onContinuousHover { phase in
                guard initial, case .active(let point) = phase else { return }
                if let firstPosition {
                    if point != firstPosition { initial = false }
                } else {
                    firstPosition = point
                }
            }.simultaneousGesture(TapGesture().onEnded { initial = false })
        }
    }
}
#endif
