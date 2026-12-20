#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class MacReviewTests: XCTestCase {
    func testStoppedAssistantOnlyOffersAnExplicitStatusCheck() async throws {
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let source = Recording(MemorySource(Drawing.content()))
            let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
            model.take(setup: .assistantStopped(.paused))
            let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 510, height: 510), [.borderless])
            defer { window.contentView = nil; window.close() }
            window.appearance = NSAppearance(named: appearance)
            window.contentView = NSHostingView(rootView: AssistantRoot(model: model) { SetupFunnelView() })
            let drive = Drive(window), check = AssistantWords.checkAssistant.said
            await drive.until("paused with status check") {
                drive.shows(AssistantWords.assistantPaused.said) && drive.has(check, role: "AXButton")
            }
            model.take(setup: .assistantStopped(.offHost))
            await drive.until("off host") { drive.shows(AssistantWords.assistantOffHost.said) }
            XCTAssertFalse(drive.has(AssistantWords.tryAgain.said, role: "AXButton"))
            XCTAssertTrue(source.calls.isEmpty)
            drive.press(check, role: "AXButton")
            await drive.until("one status check") { source.calls("makeAssistant").count == 1 }
            XCTAssertEqual(source.calls, ["makeAssistant()"])
        }
    }

    func testUnverifiedMacStatusOnlyOffersACheck() async throws {
        let source = Recording(MemorySource())
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.macContext = MacContextState(isSupported: true, hasCompletedOnboardingStep: false)
        model.macContext.contextCheck = .checking
        let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 410, height: 410), [.borderless])
        defer { window.contentView = nil; window.close() }
        window.contentView = NSHostingView(rootView: AssistantRoot(model: model) { MacProgressCard(mode: .onboarding) })
        let drive = Drive(window), check = AssistantWords.checkAssistant.said
        await drive.until("checking") { drive.shows(AssistantWords.macChecking.said) }
        XCTAssertFalse(drive.has(check, role: "AXButton"))
        let cases: [(MacContextState.ContextCheck, AssistantWords)] = [
            (.unfinished, .macUnfinished), (.unavailable, .macUnavailable), (.held, .macHeld),
        ]
        for (state, words) in cases {
            model.macContext.contextCheck = state
            await drive.until("read-only check") { drive.shows(words.said) && drive.has(check, role: "AXButton") }
            for forbidden in [AssistantWords.setupMacScanAndContinue, .setupSkipForNow, .tryAgain] {
                XCTAssertFalse(drive.has(forbidden.said, role: "AXButton"))
            }
        }
        XCTAssertTrue(source.calls.isEmpty)
    }

    func testLegacyReviewDetailsRespectTheCurrentOffer() async throws {
        let cases: [(String, AssistantWords)] = [
            ("I couldn't reach the model to check this update.", .macUpdateMissing),
            ("Analysis could not reach the model — you can continue or retry anytime.", .macPlanMissing),
            ("Analysis returned an unreadable response — you can continue or retry anytime.", .macPlanUnreadable),
            ("Could not save analysis — you can continue or retry anytime.", .macSaveFailed),
        ]
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            for mode in [MacContextPanel.Mode.onboarding, .supervision] {
                let source = Recording(MemorySource(Drawing.content()))
                let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
                model.macContext = MacContextState(isSupported: true, enabledSources: [], distillationPending: true,
                    distillationStage: "failed")
                let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 355, height: 410), [.borderless])
                defer { window.contentView = nil; window.close() }
                window.appearance = NSAppearance(named: appearance)
                window.contentView = NSHostingView(rootView: AssistantRoot(model: model) {
                    MacProgressCard(mode: mode)
                })
                let drive = Drive(window), retry = AssistantWords.tryAgain.said
                for (old, replacement) in cases {
                    model.macContext.reviewRetry = nil
                    model.macContext.distillationDetail = old
                    var active = model.macContext
                    active.distillationStage = "review"
                    XCTAssertEqual(MacAnalysis.detail(active), old)
                    XCTAssertNil(MacAnalysis.now(model.macContext))
                    for offered in [false, true] {
                        if offered {
                            model.macContext.reviewRetry = MacReviewRetry(id: "fixture", session: UUID())
                        }
                        await drive.until("stopped review, retry offered: \(offered)") {
                            drive.shows(replacement.said) && drive.shows(AssistantWords.macFailedTitle.said)
                                && drive.has(retry, role: "AXButton") == offered
                        }
                        await drive.settle()
                        XCTAssertTrue(drive.shows(replacement.said))
                        XCTAssertTrue(drive.shows(AssistantWords.macFailedTitle.said))
                        XCTAssertFalse(drive.shows(old))
                        XCTAssertFalse(drive.tree().contains { $0.value == AssistantWords.atWork.said })
                        XCTAssertFalse(drive.shows(AssistantWords.atWork.said))
                        XCTAssertFalse(drive.shows(AssistantWords.macAnalyzingNote.said))
                        XCTAssertFalse(drive.shows(AssistantWords.macStageQueued.said))
                        for step in MacAnalysis.allCases {
                            XCTAssertFalse(drive.shows(step.named.said))
                        }
                        let checks = drive.nodes(AssistantWords.checkAssistant.said, role: "AXButton")
                        XCTAssertEqual(checks.count, 1)
                        XCTAssertTrue(try XCTUnwrap(checks.first).isEnabled)
                        let retries = drive.nodes(retry, role: "AXButton")
                        XCTAssertEqual(retries.count, offered ? 1 : 0)
                        if offered { XCTAssertTrue(try XCTUnwrap(retries.first).isEnabled) }
                        XCTAssertFalse(drive.has(AssistantWords.setupMacContinue.said, role: "AXButton"))
                    }
                }
                for other in [
                    "I couldn't get a model response to check this update.",
                    "I couldn't get a model response to prepare your plan.",
                    "I couldn't use the model's answer to prepare your plan.",
                    "I couldn't finish saving the analysis.",
                    "Unrecognized review detail.",
                    "I couldn't read the model's answer to this update.",
                    cases[0].0 + " A charge may apply.",
                ] {
                    model.macContext.distillationDetail = other
                    XCTAssertEqual(MacAnalysis.detail(model.macContext), other)
                }
                XCTAssertTrue(source.calls.isEmpty)
            }
        }
    }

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
            XCTAssertTrue(drive.has(AssistantWords.checkAssistant.said, role: "AXButton"))
            drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
            await drive.until("read-only status request") { source.calls == ["refreshMacContextStatus()"] }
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
