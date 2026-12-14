#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
import AssistantUI
import SwiftUI

/// The accessory as the running application hosts it. All data and windows are
/// isolated from the installed app, and none of the desktop shortcuts are registered.
@MainActor
enum DesktopScenes {
    static func draw(to output: URL) async throws -> Bool {
        let scratch = try RosterScenes.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: scratch) }
        var content = RosterDrawing.main.content
        let now = RosterDrawing.main.now
        let decision = Question(id: "desktop-question",
            text: "Which Q3 deck should I use?\nThe copies differ on slide 7.", choices: [
            Choice(id: "updated", title: "Board deck Q3, as sent\nSent to the board on Friday"),
            Choice(id: "first", title: "Board deck Q3, final\nEdited yesterday in Keynote")
        ])
        content.main.append(Item(id: "desktop-brief", at: now,
            .brief(Brief(title: "Maya asked for October’s figures.", begins: now.addingTimeInterval(900),
                         text: "I attached the sheet to a draft reply. You have a call with Northlight in 15 minutes.",
                         attachments: [Attachment(id: "october", name: "October figures.xlsx", type: "public.data")])),
            task: TaskLine(task: "northlight", title: "Northlight"),
            offers: [Offer(id: "review", title: "Review draft", isMain: true)]))
        content.main.append(Item(id: "desktop-choice", at: now, .question(decision)))
        content.main.append(Item(id: "desktop-reminder", at: now, .reminder("The quote expires this afternoon."),
                                 notice: "Call the printer."))
        let offline = MemorySource(content)
        offline.set(Reach.unreachable)
        let disconnected = AssistantModel(source: offline, snapshots: SnapshotCache(file: scratch.appending(path: "offline.json")))
        await disconnected.prime()
        let model = AssistantModel(source: MemorySource(content), snapshots: SnapshotCache(file: scratch.appending(path: "layer.json")))
        await model.prime()
        let scenes: [(String, DesktopPage)] = [
            ("prompt", .prompt), ("draft", .prompt), ("shortcuts", .shortcuts), ("recent", .recent),
            ("new", .fresh), ("live", .live), ("chat", .conversation(.main)), ("offline", .prompt),
            ("listen", .prompt), ("transcript", .prompt), ("snapshot", .prompt), ("permission", .prompt),
            ("reminder", .item("desktop-reminder", .main)),
            ("proactive", .item("desktop-brief", .main)), ("choice", .item("desktop-choice", .main)), ("quiet", .updates),
        ]
        var valid = true
        for scheme in [ColorScheme.light, .dark] {
            let documentSize = CGSize(width: 440, height: 276)
            let document = VStack(alignment: .leading, spacing: 16) {
                Text("Northlight").font(.title).bold()
                Text("Weekly review").font(.headline)
                Divider()
                Text("October figures and the Q3 deck")
                Spacer()
            }.padding(30).frame(width: documentSize.width, height: documentSize.height)
                .background(Color(nsColor: .textBackgroundColor))
            guard let png = await MacPicture.png(of: AnyView(document), size: documentSize, scheme: scheme) else { return false }
            for (name, page) in scenes {
                let layer = DesktopLayer(model: name == "offline" ? disconnected : model)
                layer.page = page
                layer.text = name == "draft" ? "What’s next today?" : ""
                switch name {
                case "snapshot":
                    layer.stage(WindowSnapshot(application: "Notes", title: "Northlight", png: png))
                case "permission": layer.captureFailure = .permission
                case "listen", "transcript":
                    layer.voice = .listening
                    layer.levels = (0..<51).map { index in
                        let phase = Double(index)
                        return abs(sin(phase * 0.87) * cos(phase / 6))
                    }
                    if name == "transcript" { layer.transcript = "Remind me to call Maya after lunch." }
                default: break
                }
                var measured = CGSize.zero
                let maxSize = CGSize(width: 720, height: 735)
                let view = layer.surface(maximum: maxSize) { measured = $0 }
                    .shadow(color: .black.opacity(0.12), radius: 2, y: 1)
                    .shadow(color: .black.opacity(0.21), radius: 26, y: 12)
                    .frame(width: maxSize.width, height: maxSize.height)
                    .background(scheme == .dark ? Color(white: 0.075) : Color(white: 0.9))
                    .environment(\.colorScheme, scheme)
                let filename = "desktop-\(name)-\(scheme == .light ? "light" : "dark").png"
                guard let image = await MacPicture.png(of: AnyView(view), size: maxSize, scheme: scheme) else { return false }
                try image.write(to: output.appendingPathComponent(filename))
                print("\(filename)  \(Int(measured.width)) × \(Int(measured.height))")
                if measured.width <= 0 || measured.height < 50 || measured.height > maxSize.height { valid = false }
                if name == "prompt" && measured != CGSize(width: 568, height: 112) { valid = false }
            }
        }
        return valid
    }
}
#endif
