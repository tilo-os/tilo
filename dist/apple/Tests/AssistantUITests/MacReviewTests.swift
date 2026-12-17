#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class MacReviewTests: XCTestCase {
    func testFailedPendingReviewNeedsAnExplicitPressForEachAttempt() async throws {
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let first = MacReviewRetry(id: "fixture-A", session: UUID())
            let next = MacReviewRetry(id: "fixture-B", session: first.session)
            var received: [MacReviewRetry] = []
            var waiting: CheckedContinuation<Void, Never>?
            let source = Recording(MemorySource(Drawing.content()), review: { attempt in
                received.append(attempt)
                await withCheckedContinuation { waiting = $0 }
            })
            let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
            let detail = "Analysis didn't finish. Trying again may cost more."
            model.macContext = MacContextState(isSupported: true, enabledSources: [], distillationPending: true,
                distillationStage: "failed", distillationDetail: detail, briefingReady: true, lifeSummary: "Older briefing")
            XCTAssertFalse(model.macContext.isAnalyzing)
            XCTAssertFalse(model.macContext.isBriefingReady)
            XCTAssertTrue(MacAnalysis.stopped(model.macContext))
            let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 410, height: 410), [.borderless])
            defer { waiting?.resume(); window.contentView = nil; window.close() }
            window.appearance = NSAppearance(named: appearance)
            window.contentView = NSHostingView(rootView: AssistantRoot(model: model) {
                MacProgressCard(mode: appearance == .aqua ? .onboarding : .supervision)
            })
            let drive = Drive(window), retry = AssistantWords.tryAgain.said
            await drive.until("stopped with explanation") { drive.shows(detail) }
            XCTAssertTrue(drive.shows(AssistantWords.macFailedTitle.said))
            XCTAssertFalse(drive.has(retry, role: "AXButton"))
            model.macContext.reviewRetry = first
            await drive.until("retry offered") { drive.has(retry, role: "AXButton") }
            XCTAssertTrue(received.isEmpty)
            drive.press(retry, role: "AXButton")
            await drive.until("one attempt") { waiting != nil }
            model.retryMacReview(first)
            await drive.settle()
            XCTAssertFalse(try XCTUnwrap(drive.nodes(retry, role: "AXButton").first).isEnabled)
            model.macContext.reviewRetry = next
            waiting?.resume(); waiting = nil
            await drive.until("new failure can be retried") { drive.nodes(retry, role: "AXButton").first?.isEnabled == true }
            model.retryMacReview(first)
            await drive.settle()
            XCTAssertEqual(received, [first])
            drive.press(retry, role: "AXButton")
            await drive.until("explicit second attempt") { waiting != nil }
            model.macContext.distillationStage = "review"
            model.macContext.reviewRetry = nil
            waiting?.resume(); waiting = nil
            await drive.until("review in progress") { !drive.has(retry, role: "AXButton") }
            XCTAssertEqual(MacAnalysis.now(model.macContext), .review)
            XCTAssertEqual(received, [first, next])
            XCTAssertTrue(source.calls("scanMacContextNow").isEmpty)
            model.macContext.distillationStage = "ready"
            model.macContext.distillationPending = false
            XCTAssertTrue(model.macContext.isBriefingReady)
            await drive.settle()
            XCTAssertFalse(drive.shows(AssistantWords.macFailedTitle.said))
            XCTAssertFalse(drive.has(retry, role: "AXButton"))
        }
    }
}
#endif
