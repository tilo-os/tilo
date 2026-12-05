#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

/// The sidebar's logo, presence tiles and spoken writing state in an offscreen window.
@MainActor
final class SidebarSignTests: XCTestCase {
    private func until(_ what: String, _ holds: () -> Bool, file: StaticString = #filePath, line: UInt = #line) async {
        for _ in 0..<400 {
            if holds() { return }
            try? await Task.sleep(for: .milliseconds(5))
        }
        XCTFail("it never came: \(what)", file: file, line: line)
    }

    // MARK: What the model says

    func testARowIsWritingExactlyWhileItsConversationHasAReplyInWork() async {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        let agent = Chat.subAgent("usage-drop")
        await until("both conversations are held") { model.conversation(.main).isLoaded && model.conversation(agent).isLoaded }
        XCTAssertFalse(model.isWriting(.main), "a row wrote before any reply was begun")
        XCTAssertFalse(model.isWriting(agent))

        // The assistant begins a reply in the main chat: that row writes, and no other.
        source.setAnswering(true)
        await until("the main chat's row writes") { model.isWriting(.main) }
        XCTAssertFalse(model.isWriting(agent), "a sub-agent's row wrote while the assistant did")
        // The reply grows: it is in work still.
        source.post(Item(id: "reply", at: Drawing.now, .message(Message(.assistant, "Looking"))))
        await until("the reply's first words") { model.conversation(.main).items.last?.id == "reply" }
        XCTAssertTrue(model.isWriting(.main), "the row was at rest while its reply grew")
        // The reply is whole: the row is at rest.
        source.setAnswering(false)
        await until("the main chat's row is at rest") { !model.isWriting(.main) }

        // A sub-agent writes: its own row, and not the main chat's.
        source.setAnswering(true, in: agent)
        await until("the sub-agent's row writes") { model.isWriting(agent) }
        XCTAssertFalse(model.isWriting(.main), "the main chat's row wrote while a sub-agent did")
        // Its answer ends before it is whole: at rest again.
        try? await source.stopAnswering(in: agent)
        await until("the sub-agent's row is at rest") { !model.isWriting(agent) }
        // The row and the conversation say one thing: the line under a reply in work reads the same.
        for chat in [Chat.main, agent] {
            XCTAssertEqual(model.isWriting(chat), model.conversation(chat).isAnswering)
        }
    }

    // MARK: How the dots move

    func testTheDotsRiseAndFallOneAfterTheOtherAndAWaveTakesTheAppsMeasure() {
        XCTAssertEqual(Motion.wave, 1.2, accuracy: 0.001)
        let moments = stride(from: 0.0, to: Motion.wave, by: Motion.wave / 240).map { $0 }
        let lifts = moments.map { Wave.lifts(at: $0) }
        XCTAssertTrue(lifts.allSatisfy { $0.count == 3 && $0.allSatisfy { $0 >= 0 && $0 <= 1 } }, "a dot sank under its line or rose past its highest")
        // Each dot is at its highest once in a wave: the first before the second before the third.
        var highest: [TimeInterval] = []
        for dot in 0..<3 {
            let top = lifts.map { $0[dot] }.max() ?? 0
            XCTAssertEqual(top, 1, accuracy: 0.01, "dot \(dot) never rises whole")
            highest.append(moments[lifts.firstIndex { $0[dot] == top } ?? 0])
        }
        XCTAssertLessThan(highest[0], highest[1])
        XCTAssertLessThan(highest[1], highest[2])
        // A wave begins with every dot on its line and ends so, and then it begins again.
        XCTAssertEqual(Wave.lifts(at: 0), [0, 0, 0])
        XCTAssertEqual(Wave.lifts(at: Motion.wave * 0.9), [0, 0, 0])
        for moment in [0.1, 0.5, 0.8] {
            let one = Wave.lifts(at: moment), next = Wave.lifts(at: moment + Motion.wave)
            for dot in 0..<3 { XCTAssertEqual(one[dot], next[dot], accuracy: 0.0001) }
        }
    }

    // MARK: What is drawn

    private struct Picture {
        let pixels: NSBitmapImageRep
        let scale: CGFloat

        func point(_ x: Int, _ y: Int) -> [Int] {
            colour(Int(CGFloat(x) * scale), Int(CGFloat(y) * scale))
        }

        /// Red, green and blue from 0 to 255 at a place counted in the picture's own dots from the top left.
        func colour(_ x: Int, _ y: Int) -> [Int] {
            guard let colour = pixels.colorAt(x: x, y: y), colour.numberOfComponents >= 3 else { return [-1, -1, -1] }
            var parts = [CGFloat](repeating: 0, count: colour.numberOfComponents)
            colour.getComponents(&parts)
            return parts.prefix(3).map { Int(($0 * 255).rounded()) }
        }
    }

    private func far(_ one: [Int], _ other: [Int]) -> Int {
        zip(one, other).map { abs($0 - $1) }.max() ?? 255
    }

    /// The sidebar as the app draws it at a width, kept as a picture when TILO_SHOTS_DIR names a folder.
    private func drawn(_ model: AssistantModel, _ scheme: ColorScheme, width: CGFloat, as name: String) async -> Picture {
        if let faces = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] { Typeface.register(in: URL(fileURLWithPath: faces)) }
        let size = CGSize(width: width, height: 360)
        let view = AssistantRoot(model: model) {
            Sidebar().background(Token.content)
        }
        .environment(\.colorScheme, scheme)
        .frame(width: size.width, height: size.height)
        let hosting = NSHostingView(rootView: view)
        hosting.frame = CGRect(origin: .zero, size: size)
        let window = HeldWindow.make(hosting.frame, [.borderless])
        let look = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
        window.appearance = look
        hosting.appearance = look
        window.contentView = hosting
        defer {
            window.contentView = nil
            window.close()
        }
        await Drive(window).settle(400)
        guard let pixels = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else {
            XCTFail("the window gave no picture of itself")
            return Picture(pixels: NSBitmapImageRep(), scale: 1)
        }
        hosting.cacheDisplay(in: hosting.bounds, to: pixels)
        if let folder = ProcessInfo.processInfo.environment["TILO_SHOTS_DIR"] {
            try? FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
            let file = "sidebar-\(name)-\(Int(width))-\(scheme == .dark ? "dark" : "light").png"
            try? pixels.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: folder).appendingPathComponent(file))
        }
        return Picture(pixels: pixels, scale: CGFloat(pixels.pixelsWide) / size.width)
    }

    private func model(_ source: MemorySource = Drawing.source()) async -> AssistantModel {
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        await until("the main chat is held") { model.conversation(.main).isLoaded && model.person != nil }
        return model
    }

    /// The toolbar carries the logo in ink; in the roster it sits inside a contrasting tile.
    func testTheHeaderLogoAndTheMainChatTileStayDistinctOnEitherGround() async {
        for scheme in [ColorScheme.light, .dark] {
            for width: CGFloat in [300, 393] {
                for selected in [true, false] {
                    let model = await model()
                    if !selected { model.place = .assistantView }
                    let picture = await drawn(model, scheme, width: width, as: selected ? "selected" : "plain")
                    let logo = picture.point(98, 26), header = picture.point(85, 26)
                    let mark = picture.point(32, 79), tile = picture.point(20, 79), row = picture.point(12, 79)
                    XCTAssertGreaterThan(far(logo, header), 150)
                    XCTAssertGreaterThan(far(mark, tile), 150)
                    XCTAssertGreaterThan(far(tile, row), 120)
                    XCTAssertGreaterThan(far(logo, mark), 150)
                }
            }
        }
    }

    /// The main mark's wings indicate a reply in progress; the middle stays anchored.
    func testAReplyMovesTheMainTilesWingsAndLeavesItsCenterInPlace() async throws {
        for scheme in [ColorScheme.light, .dark] {
            let source = Drawing.source()
            let model = await model(source)
            let idle = await drawn(model, scheme, width: 300, as: "at-rest")
            func topOfWing(_ picture: Picture, at x: Int) throws -> Int {
                try XCTUnwrap((68...89).first { y in far(picture.point(x, y), picture.point(20, y)) > 65 })
            }
            let left = try topOfWing(idle, at: 26), right = try topOfWing(idle, at: 40)
            source.setAnswering(true)
            await until("the main chat's row writes") { model.isWriting(.main) }
            // A moving wing crosses its resting position twice per cycle.
            var moved = false
            for frame in 0..<4 {
                let working = await drawn(model, scheme, width: 300, as: "writing-\(frame)")
                XCTAssertLessThanOrEqual(far(idle.point(32, 79), working.point(32, 79)), 1)
                let dyLeft = try topOfWing(working, at: 26) - left
                let dyRight = try topOfWing(working, at: 40) - right
                if dyLeft * dyRight < 0 { moved = true; break }
            }
            XCTAssertTrue(moved, "the side marks never moved in opposite directions")
        }
    }

    // MARK: What is read out

    /// A row that writes is read out as writing, by the word the conversation says under a
    /// reply in work, and a row at rest says nothing of it.
    func testARowThatWritesIsReadOutAsWritingByTheConversationsOwnWord() async throws {
        let started = try await Started.app()
        defer { started.end() }
        let drive = started.drive, source = started.source.inner
        typealias W = AssistantWords
        let agent = "Usage drop: investigate, Coder, working"
        func value(_ label: String) -> String? { drive.nodes(label, role: "AXButton").first?.value }
        XCTAssertEqual(value(W.mainChat.said), "", "the main chat's row said something of writing at rest")
        XCTAssertEqual(value(agent), "")

        source.setAnswering(true)
        await drive.until("the main chat's row is read out as writing") { value(W.mainChat.said) == W.answering.said }
        XCTAssertEqual(value(agent), "", "a sub-agent that does not write was read out as writing")
        source.setAnswering(false)
        await drive.until("the main chat's row says nothing of writing again") { value(W.mainChat.said) == "" }

        source.setAnswering(true, in: .subAgent("usage-drop"))
        await drive.until("the sub-agent's row is read out as writing") { value(agent) == W.answering.said }
        XCTAssertEqual(value(W.mainChat.said), "")
        drive.picture("mac-window-a-sub-agent-writes")
    }
}
#endif
