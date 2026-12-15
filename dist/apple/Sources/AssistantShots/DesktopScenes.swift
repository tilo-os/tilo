#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
import AssistantMacContext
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
        content.main.append(Item(id: "desktop-choice", at: now, .question(decision),
                                 task: TaskLine(task: "board", title: "Board meeting  ·  Friday")))
        let today = Date()
        let reminderTime = Calendar.current.date(bySettingHour: 10, minute: 24, second: 0, of: today) ?? today
        content.main.append(Item(id: "desktop-reminder", at: today, .reminder("You set this reminder 30 minutes ago."),
                                 notice: "Call Jonas"))
        content.main.append(Item(id: "desktop-schedule", at: now, .event(EventCard(
            text: "", automation: Automation(id: "call", sort: .scheduled, title: "Call the printer",
                                             summary: "Today at 10:14", once: true),
            question: "review", choices: [Choice(id: "show", title: "Show details"), Choice(id: "undo", title: "Undo")]))))
        content.main.append(Item(id: "desktop-result", at: now, .report("I’ll use the copy sent to investors."),
                                 task: TaskLine(task: "board", title: "Board deck selected"),
                                 offers: [Offer(id: "undo", title: "Undo"), Offer(id: "open", title: "Show deck")]))
        let offline = MemorySource(content)
        offline.set(Reach.unreachable)
        let disconnected = AssistantModel(source: offline, snapshots: SnapshotCache(file: scratch.appending(path: "offline.json")))
        await disconnected.prime()
        let model = AssistantModel(source: MemorySource(content), snapshots: SnapshotCache(file: scratch.appending(path: "layer.json")))
        await model.prime()
        let deck = LiveThing(id: "northlight", title: "Northlight review", reference: "record:so.tilo.slides:northlight", appName: "Slides")
        let slides = LiveThing(id: "slides", title: "Slides", reference: "record:so.tilo.slides:" + OpenLink.primaryRecord)
        let note = LiveThing(id: "document", title: "Weekly review", reference: "record:so.tilo.notes:week")
        let scenes: [(String, DesktopPage)] = [
            ("prompt", .prompt), ("draft", .prompt), ("shortcuts", .shortcuts), ("recent", .recent),
            ("new", .fresh), ("live", .live), ("app-preview", .detail(slides)),
            ("document-note", .detail(note)), ("document-deck", .detail(deck)),
            ("review-draft", .item("maya", .main)), ("schedule", .item("desktop-schedule", .main)),
            ("result", .item("desktop-result", .main)),
            ("chat", .conversation(.main)), ("offline", .prompt),
            ("listen", .prompt), ("transcript", .prompt), ("snapshot", .prompt), ("permission", .prompt),
            ("context", .prompt), ("context-permission", .prompt), ("context-voice", .prompt),
            ("context-ready", .prompt), ("context-draft", .prompt), ("context-image", .prompt),
            ("notifications", .notificationSettings),
            ("snoozed", .snoozed(DesktopSnooze(item: "desktop-reminder", chat: .main, request: "example",
                                              due: reminderTime))),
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
            let notes = WindowContext(application: "Notes", title: "Northlight",
                                      outline: "Heading · Weekly review\nText · October figures and the Q3 deck", primary: true)
            let sheets = WindowContext(application: "Sheets", title: "October metrics",
                                       outline: "Table · Active clinics\n  Row · October · 41", primary: false)
            let samples: [(CaptureWindow, MacWindowReading)] = [
                (CaptureWindow(id: 1, owner: 101, application: notes.application, title: notes.title,
                               frame: .init(x: 0, y: 0, width: 660, height: 520), primary: true), .ready(notes, partial: false)),
                (CaptureWindow(id: 2, owner: 102, application: sheets.application, title: sheets.title,
                               frame: .init(x: 660, y: 0, width: 660, height: 520), primary: false), .ready(sheets, partial: true)),
                (CaptureWindow(id: 3, owner: 103, application: "Calendar", title: "Today",
                               frame: .init(x: 0, y: 520, width: 1024, height: 340), primary: false), .unavailable),
            ]
            for (name, page) in scenes {
                let layer = DesktopLayer(model: name == "offline" ? disconnected : model)
                layer.showing = true
                layer.page = page
                layer.text = name == "draft" || name == "offline" ? "What’s up next today?" : ""
                model.drafts[.main]?.files = []
                if name == "context-draft" {
                    model.drafts[.main] = Draft(text: "Summarize the changes.", files: [
                        Draft.File(snapshot: png, name: "Notes window.png", windowContext: [notes, sheets]),
                    ])
                } else if name.hasPrefix("context") {
                    layer.stage(WindowSnapshot(application: notes.application, title: notes.title, png: png))
                    if name != "context-image" {
                        layer.windowContext.showExample(samples, mode: .nearby, needsAccess: name == "context-permission")
                    }
                    layer.inspecting = ["context", "context-permission", "context-image"].contains(name)
                }
                switch name {
                case "snapshot":
                    layer.stage(WindowSnapshot(application: "Notes", title: "Northlight", png: png))
                case "permission": layer.captureFailure = .permission
                case "listen", "transcript", "context-voice":
                    layer.voice = .listening
                    layer.levels = (0..<51).map { index in
                        let phase = Double(index)
                        return abs(sin(phase * 0.87) * cos(phase / 6))
                    }
                    if name == "transcript" { layer.transcript = "Remind me to call Maya after lunch." }
                    if name == "context-voice" { layer.transcript = "Compare the figures with my notes." }
                default: break
                }
                var measured = CGSize.zero
                let maxSize = CGSize(width: 720, height: 735)
                let view = layer.surface(maximum: maxSize, live: { _ in
                    AnyView(document.frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(Color(nsColor: .underPageBackgroundColor)))
                }) { measured = $0 }
                    // This bitmap context reverses the y axis of drop-shadow offsets.
                    .shadow(color: Color(red: 0.025, green: 0.035, blue: 0.072).opacity(0.12), radius: 1, y: -1)
                    .shadow(color: Color(red: 0.025, green: 0.035, blue: 0.072).opacity(0.21), radius: 16, y: -12)
                    .frame(width: maxSize.width, height: maxSize.height)
                    .background(scheme == .dark ? Color(white: 0.075) : Color(white: 0.9))
                    .environment(\.colorScheme, scheme)
                let filename = "desktop-\(name)-\(scheme == .light ? "light" : "dark").png"
                guard let image = await MacPicture.png(of: AnyView(view), size: maxSize, scheme: scheme) else { return false }
                try image.write(to: output.appendingPathComponent(filename))
                print("\(filename)  \(Int(measured.width)) × \(Int(measured.height))")
                if measured.width <= 0 || measured.height < 50 || measured.height > maxSize.height { valid = false }
                if let expected = referenceSizes[name], measured != expected {
                    print("Size mismatch for \(name). Expected \(expected), got \(measured).")
                    valid = false
                }
            }
        }
        return valid
    }

    // Fixed-size fixtures from the desktop components. Dynamic conversation
    // heights, large window reviews and access explanations depend on content.
    private static let referenceSizes: [String: CGSize] = [
        "prompt": .init(width: 568, height: 112), "draft": .init(width: 568, height: 112),
        "new": .init(width: 568, height: 169), "shortcuts": .init(width: 454, height: 527),
        "snapshot": .init(width: 568, height: 194), "offline": .init(width: 568, height: 181),
        "app-preview": .init(width: 612, height: 471), "document-deck": .init(width: 612, height: 451),
        "document-note": .init(width: 568, height: 459), "notifications": .init(width: 420, height: 373),
        "result": .init(width: 392, height: 147), "snoozed": .init(width: 364, height: 106)
    ]
}
#endif
