#if os(macOS)
import AppKit
import AssistantCore
import AssistantMacContext
@testable import AssistantUI
import ImageIO
import UniformTypeIdentifiers
import XCTest

/// Synthetic window identities, pixels and AX responses only. No capture
/// permission checks, desktop enumeration, OCR requests or screen reads.
@MainActor
final class DesktopWindowCaptureTests: XCTestCase {
    private let primary = CaptureWindow(id: 41, owner: 7, application: "Atelier", title: "Untitled",
                                        frame: CGRect(x: 0, y: 0, width: 900, height: 600), primary: true)
    private let neighbor = CaptureWindow(id: 42, owner: 8, application: "Library", title: "Reference",
                                         frame: CGRect(x: 900, y: 0, width: 600, height: 600), primary: false)

    private func context(access: Bool, screen: Bool, frame: WindowSnapshot.Frame? = nil) -> DesktopWindowContext {
        let context = DesktopWindowContext()
        context.trusted = { access }
        context.screenAccess = { screen }
        context.request = { XCTFail("Preparation must not prompt") }
        context.visible = { $0.sources }
        context.read = { window in
            guard access else { XCTFail("No permission for AX"); return .permission }
            let text = WindowContext(application: window.application, title: window.title,
                                     outline: window.primary ? "Sizes\n  Width 180" : "Optional material",
                                     primary: window.primary)
            return .ready(text, partial: true)
        }
        context.captureFrame = { window in
            guard screen, window.primary, let frame else {
                XCTFail("Unexpected pixel request")
                throw WindowSnapshot.Failure.unavailable
            }
            return frame
        }
        context.recognizeText = { _, _, _ in XCTFail("Unexpected OCR request"); return .empty }
        return context
    }

    private func until(_ condition: () -> Bool) async throws {
        for _ in 0..<250 {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTFail("Synthetic capture did not settle")
        throw CancellationError()
    }

    private func pattern(noise: Bool = false) throws -> WindowSnapshot.Frame {
        let width = 2_048, height = 1_024
        var bytes = Data(repeating: 0, count: width * height)
        bytes.withUnsafeMutableBytes { (pixels: UnsafeMutableRawBufferPointer) in
            if noise {
                var state: UInt32 = 1
                for i in pixels.indices {
                    state = state &* 1_664_525 &+ 1_013_904_223
                    pixels[i] = UInt8(truncatingIfNeeded: state >> 24)
                }
            } else {
                // The bottom half is a white sentinel outside the approved area.
                memset(pixels.baseAddress!.advanced(by: width * height / 2), 255, width * height / 2)
            }
        }
        let provider = try XCTUnwrap(CGDataProvider(data: bytes as CFData))
        let image = try XCTUnwrap(CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 8,
                                         bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                                         bitmapInfo: [], provider: provider, decode: nil, shouldInterpolate: false,
                                         intent: .defaultIntent))
        return WindowSnapshot.Frame(image)
    }

    private func decode(_ data: Data, type: UTType) throws -> CGImage {
        let source = try XCTUnwrap(CGImageSourceCreateWithData(data as CFData, nil))
        let identifier = try XCTUnwrap(CGImageSourceGetType(source))
        XCTAssertEqual(identifier as String, type.identifier)
        return try XCTUnwrap(CGImageSourceCreateImageAtIndex(source, 0, nil))
    }

    func testFilteredSharingStateAllowsOnlyTheSeparatelyAuthorizedTextPath() async throws {
        // Core Graphics returns zero across processes for an ordinary Finder
        // window when Screen Recording is off. It also withholds the title.
        for value in [0, nil] as [Int?] {
            let row = WindowTarget.Candidate(owner: 11, number: 44, layer: 0, alpha: 1,
                                             bounds: primary.frame, title: "", sharingState: value)
            let target = row.target(application: "Finder", bundle: "com.apple.finder", browser: false, screenAccess: false)
            XCTAssertThrowsError(try WindowSnapshot.prepare(target, accessibility: false, screen: false)) {
                XCTAssertEqual($0 as? WindowSnapshot.Failure, .permission)
            }
            let capture = try WindowSnapshot.prepare(target, accessibility: true, screen: false)
            let context = context(access: true, screen: false)
            context.attach(capture)
            try await until { !context.pending }
            XCTAssertEqual(context.validatedSelection().first?.application, "Finder")
            XCTAssertTrue(context.needsScreenAccess)
            XCTAssertNil(context.image)
            // A new grant cannot turn a previous text-only choice into a frame.
            context.screenAccess = { true }
            context.attach(capture)
            try await until { !context.pending }
            XCTAssertFalse(context.imagePending)
            XCTAssertNil(context.image)
            let blocked = row.target(application: "Finder", bundle: "com.apple.finder", browser: false, screenAccess: true)
            XCTAssertThrowsError(try WindowSnapshot.prepare(blocked, accessibility: true, screen: true)) {
                XCTAssertEqual($0 as? WindowSnapshot.Failure, .protected)
            }
        }
    }

    func testNoScreenPermissionStillReadsOneWindowAndNoPermissionDoesNothing() async throws {
        let capture = WindowSnapshot(source: primary)
        let context = context(access: true, screen: false)
        context.attach(capture)
        try await until { !context.pending }
        XCTAssertEqual(context.mode, .window)
        XCTAssertTrue(context.needsScreenAccess)
        XCTAssertFalse(context.needsAccess)
        XCTAssertNil(context.image)
        XCTAssertNil(context.preparedPNG)
        XCTAssertTrue(capture.png.isEmpty)
        let attachment = try await context.attachmentPNG()
        XCTAssertNil(attachment)
        let selected = try XCTUnwrap(context.validatedSelection().first)
        XCTAssertFalse(selected.pictured)
        XCTAssertTrue(selected.partial)
        XCTAssertTrue(selected.reference.contains("Width 180"))
        context.trusted = { false }
        XCTAssertTrue(context.validatedSelection().isEmpty)
        let denied = self.context(access: false, screen: false)
        denied.attach(capture)
        XCTAssertTrue(denied.needsAccess && denied.needsScreenAccess)
        XCTAssertFalse(denied.canShare)
        XCTAssertFalse(denied.pending)
    }

    func testPrimaryTextIsReadyWhilePixelsAndAnOptionalNeighborAreStillPending() async throws {
        let context = context(access: true, screen: true)
        let wait = CaptureGate()
        let original = try pattern()
        let sources = [primary, neighbor]
        context.visible = { _ in sources }
        context.captureFrame = { _ in await wait.frame(original) }
        let read = context.read
        context.read = { source in
            if !source.primary { await wait.neighbor() }
            return await read(source)
        }
        context.attach(WindowSnapshot(source: primary))
        try await until { !context.pending && wait.picture != nil }
        XCTAssertTrue(context.imagePending)
        XCTAssertEqual(context.selected.map(\.application), ["Atelier"])
        XCTAssertNil(wait.other)
        context.choose(.nearby)
        try await until { wait.other != nil }
        XCTAssertFalse(context.pending)
        XCTAssertEqual(context.validatedSelection().map(\.application), ["Atelier"])
        wait.other?.resume()
        wait.picture?.resume()
        try await until { context.image != nil && wait.finished }
        XCTAssertFalse(context.includesImage)
        XCTAssertNil(context.preparedPNG)
        XCTAssertEqual(context.selected.map(\.application), ["Atelier"])
        let evidence = try await context.reviewedImage()
        XCTAssertNil(evidence)
        context.clear()
        XCTAssertNil(context.thumbnail)
        XCTAssertNil(context.image)
        XCTAssertTrue(context.readings.isEmpty)
    }

    func testReviewedCropKeepsOriginalCoordinatesAndExcludesOutsidePixelsFromBothEncodings() async throws {
        let frame = try pattern()
        let context = context(access: true, screen: true, frame: frame)
        context.attach(WindowSnapshot(source: primary))
        try await until { context.image != nil }
        XCTAssertEqual(context.image?.width, 2_048)
        XCTAssertEqual(context.thumbnail?.width, 192)
        context.setRegion(CGRect(x: 64.2, y: 0, width: 1_900, height: 512))
        XCTAssertEqual(context.region, CGRect(x: 65, y: 0, width: 1_899, height: 512))
        XCTAssertFalse(context.includesImage)
        context.setIncludesImage(true)
        XCTAssertEqual(context.selected.first?.pictured, true)
        let evidence = try await context.reviewedImage()
        let photo = try XCTUnwrap(evidence)
        XCTAssertEqual(photo.region, context.region)
        XCTAssertEqual(photo.originalSize, CGSize(width: 2_048, height: 1_024))
        let image = try decode(photo.data, type: .jpeg)
        XCTAssertEqual(photo.pixelSize, CGSize(width: image.width, height: image.height))
        XCTAssertEqual(image.width, 1_280)
        XCTAssertLessThanOrEqual(photo.data.count, 192 * 1_024)
        let png = try await context.attachmentPNG()
        let attachment = try decode(XCTUnwrap(png), type: .png)
        XCTAssertEqual(attachment.width, 1_899)
        XCTAssertEqual(attachment.height, 512)
        for result in [attachment, image] {
            let pixel = try XCTUnwrap(CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 1,
                                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0))
            pixel.interpolationQuality = .high
            pixel.draw(result, in: CGRect(x: 0, y: 0, width: 1, height: 1))
            XCTAssertLessThan(try XCTUnwrap(pixel.data).load(as: UInt8.self), 10)
        }
        context.setRegion(nil)
        XCTAssertFalse(context.includesImage)
        context.setIncludesImage(true)
        context.toggle(primary)
        XCTAssertNil(context.image)
        XCTAssertNil(context.thumbnail)
        XCTAssertFalse(context.includesImage)
        XCTAssertTrue(context.selected.isEmpty)
        let excluded = try await context.reviewedImage()
        XCTAssertNil(excluded)
    }

    func testNoisyImageFitsBudgetAndInvalidCropNeverFallsBackToFullImage() async throws {
        let frame = try pattern(noise: true)
        XCTAssertThrowsError(try frame.cropped(to: .zero))
        XCTAssertThrowsError(try frame.cropped(to: CGRect(x: -1, y: 0, width: 100, height: 100)))
        let evidence = try await frame.reviewedImage(region: nil)
        let result = try decode(evidence.data, type: .jpeg)
        XCTAssertLessThanOrEqual(evidence.data.count, 192 * 1_024)
        XCTAssertLessThanOrEqual(max(result.width, result.height), 1_280)
        XCTAssertGreaterThan(result.width, 0)
        XCTAssertEqual(evidence.region, frame.bounds)
    }

    func testAConfirmedBrowserStillHonorsPrivateTextBeforePreparingAPreview() async throws {
        let browser = WindowTarget.Candidate(owner: 11, number: 44, layer: 0, alpha: 1, bounds: primary.frame,
                                             title: "Work", sharingState: 1)
            .target(application: "Browser", bundle: "com.apple.Safari", browser: true, screenAccess: true)
        var once = browser
        once.source = try XCTUnwrap(browser.source?.confirmingRegularWindow())
        let capture = try WindowSnapshot.prepare(once, accessibility: true, screen: true)
        let sensitive = context(access: true, screen: true)
        sensitive.read = { _ in
            await Task.yield()
            return .protected
        }
        sensitive.attach(capture)
        try await until { !sensitive.pending && !sensitive.imagePending }
        XCTAssertFalse(sensitive.canShare)
        XCTAssertNil(sensitive.image)
        let permitted = context(access: false, screen: true, frame: try pattern())
        permitted.attach(try WindowSnapshot.prepare(once, accessibility: false, screen: true))
        try await until { !permitted.imagePending }
        XCTAssertNotNil(permitted.image)
        XCTAssertFalse(permitted.canShare)
        permitted.setIncludesImage(true)
        XCTAssertTrue(permitted.validImageApproval)
        let unconfirmed = try XCTUnwrap(browser.source)
        permitted.visible = { _ in [unconfirmed] }
        XCTAssertFalse(permitted.validImageApproval)
        let protected = WindowTarget.Candidate(owner: 11, number: 44, layer: 0, alpha: 1, bounds: primary.frame,
                                               title: "Private Browsing", sharingState: 1)
            .target(application: "Browser", bundle: "com.apple.Safari", browser: true, screenAccess: true)
        XCTAssertThrowsError(try WindowSnapshot.prepare(protected, accessibility: true, screen: true)) {
            XCTAssertEqual($0 as? WindowSnapshot.Failure, .protected)
        }
    }

    func testProtectedAndRedactedSourcesCannotExposePixels() async throws {
        let blocked = CaptureWindow(id: 1, owner: 2, application: "Browser", title: "Unmarked",
                                    frame: primary.frame, primary: true, browser: true)
        let forbidden = context(access: true, screen: true)
        forbidden.read = { _ in XCTFail("No AX read of a protected source"); return .empty }
        forbidden.attach(WindowSnapshot(source: blocked))
        XCTAssertEqual(forbidden.readings[blocked.id], .protected)
        XCTAssertFalse(forbidden.canShare)
        let context = context(access: true, screen: true, frame: try pattern())
        context.read = { _ in .redacted(nil) }
        context.attach(WindowSnapshot(source: primary))
        try await until { !context.pending && !context.imagePending }
        context.setIncludesImage(true)
        XCTAssertFalse(context.includesImage)
        XCTAssertNil(context.image)
        XCTAssertFalse(context.canRecognize)
    }

    func testLocalOCRReadsOnlyTheChosenAreaAndCannotSurviveAChangedCrop() async throws {
        let context = context(access: false, screen: true, frame: try pattern())
        let region = CGRect(x: 12, y: 20, width: 600, height: 320)
        context.recognizeText = { _, crop, source in
            XCTAssertEqual(crop, region)
            return .ready(WindowContext(application: source.application, title: source.title,
                                        outline: "Read from selected area", primary: true), partial: true)
        }
        context.attach(WindowSnapshot(source: primary))
        try await until { context.canRecognize }
        XCTAssertTrue(context.needsAccess)
        XCTAssertFalse(context.canShare)
        context.setRegion(region)
        context.recognize()
        try await until { !context.pending }
        XCTAssertEqual(context.validatedSelection().first?.outline, "Read from selected area")
        XCTAssertFalse(context.includesImage)
        let approved = try XCTUnwrap(context.selected.first)
        context.captureFrame = { _ in XCTFail("Verifying OCR must never recapture the window"); throw CancellationError() }
        let verified = await context.verify(approved)
        XCTAssertTrue(verified)
        context.setRegion(nil)
        let invalid = await context.verify(approved)
        XCTAssertFalse(invalid)
        XCTAssertFalse(context.recognized)
        XCTAssertTrue(context.selected.isEmpty)
        XCTAssertFalse(context.canShare)
    }

    func testVerificationChecksTheSameAuthorizedSourceWithoutReplacingReviewedEvidence() async throws {
        let context = context(access: true, screen: false)
        context.attach(WindowSnapshot(source: primary))
        try await until { !context.pending }
        let approved = try XCTUnwrap(context.validatedSelection().first)
        let unchanged = await context.verify(approved)
        XCTAssertTrue(unchanged)
        context.read = { source in
            .ready(WindowContext(application: source.application, title: source.title,
                                 outline: "Unreviewed change", primary: true), partial: true)
        }
        let changed = await context.verify(approved)
        XCTAssertFalse(changed)
        context.read = { _ in .permission }
        let refused = await context.verify(approved)
        XCTAssertFalse(refused)
        context.read = { _ in XCTFail("No read after authorization ended"); return .empty }
        context.trusted = { false }
        let revoked = await context.verify(approved)
        XCTAssertFalse(revoked)
        context.trusted = { true }
        context.visible = { _ in [] }
        let missing = await context.verify(approved)
        XCTAssertFalse(missing)
        XCTAssertEqual(context.selected, [approved])
    }

    func testImageTextCanReplaceControlsWithoutDuplicatingOrLosingAppTextOnFailure() async throws {
        let context = context(access: true, screen: true, frame: try pattern())
        context.attach(WindowSnapshot(source: primary))
        try await until { context.canRecognize }
        let existing = try XCTUnwrap(context.selected.first)
        context.recognizeText = { _, _, _ in .empty }
        context.recognize()
        try await until { !context.pending }
        XCTAssertTrue(context.recognitionFailed)
        XCTAssertEqual(context.selected, [existing])
        context.recognizeText = { _, _, source in
            .ready(WindowContext(application: source.application, title: source.title,
                                 outline: "Visible on canvas", primary: true), partial: true)
        }
        context.recognize()
        try await until { !context.pending }
        XCTAssertEqual(context.selected.map(\.outline), ["Visible on canvas"])
        XCTAssertFalse(context.includesImage)
        context.useAppText()
        try await until { !context.pending }
        XCTAssertEqual(context.selected, [existing])

        let wait = CaptureGate()
        context.recognizeText = { _, _, _ in await wait.neighbor(); return .empty }
        context.recognize()
        try await until { wait.other != nil }
        context.toggle(primary)
        wait.other?.resume()
        try await until { wait.finished }
        XCTAssertTrue(context.readings.isEmpty)
        XCTAssertTrue(context.selected.isEmpty)
        XCTAssertNil(context.image)
    }

    func testExclusionDuringVerificationCancelsEvenAnIdenticalReply() async throws {
        let context = context(access: true, screen: false)
        context.attach(WindowSnapshot(source: primary))
        try await until { !context.pending }
        let approved = try XCTUnwrap(context.selected.first)
        let original = try XCTUnwrap(context.readings[primary.id])
        let wait = CaptureGate()
        context.read = { _ in await wait.neighbor(); return original }
        let checking = Task { await context.verify(approved) }
        try await until { wait.other != nil }
        context.toggle(primary)
        wait.other?.resume()
        let accepted = await checking.value
        XCTAssertFalse(accepted)
        XCTAssertTrue(context.selected.isEmpty)
    }

    func testChangedWindowAndRevokedScreenAccessInvalidateApproval() async throws {
        let frame = try pattern()
        for revoked in [false, true] {
            let context = context(access: true, screen: true, frame: frame)
            context.attach(WindowSnapshot(source: primary))
            try await until { context.image != nil }
            context.setIncludesImage(true)
            XCTAssertTrue(context.validImageApproval)
            if revoked { context.screenAccess = { false } }
            else { context.visible = { _ in [] } }
            XCTAssertFalse(context.validImageApproval)
            do {
                _ = try await context.reviewedImage()
                XCTFail("A lost source must not deliver pixels")
            } catch let failure as WindowSnapshot.Failure {
                XCTAssertEqual(failure, revoked ? .permission : .unavailable)
            }
            XCTAssertNil(context.image)
            XCTAssertFalse(context.includesImage)
            if !revoked { XCTAssertTrue(context.validatedSelection().isEmpty) }
        }
    }

    func testRevocationDropsDependentDataAndDoesNotAutoCaptureOnARegrant() async throws {
        let context = context(access: true, screen: true, frame: try pattern())
        context.attach(WindowSnapshot(source: primary))
        try await until { context.image != nil }
        context.setIncludesImage(true)
        context.screenAccess = { false }
        context.checkPermissions()
        XCTAssertNil(context.image)
        XCTAssertNil(context.thumbnail)
        XCTAssertFalse(context.includesImage)
        XCTAssertEqual(context.selected.first?.pictured, false)
        context.trusted = { false }
        context.checkPermissions()
        XCTAssertTrue(context.readings.isEmpty)
        XCTAssertTrue(context.selected.isEmpty)
        context.trusted = { true }
        context.screenAccess = { true }
        context.checkPermissions()
        XCTAssertFalse(context.pending || context.imagePending || context.canShare)
    }
}

@MainActor private final class CaptureGate {
    var picture: CheckedContinuation<Void, Never>?
    var other: CheckedContinuation<Void, Never>?
    var finished = false

    func frame(_ image: WindowSnapshot.Frame) async -> WindowSnapshot.Frame {
        await withCheckedContinuation { picture = $0 }
        return image
    }
    func neighbor() async {
        await withCheckedContinuation { other = $0 }
        finished = true
    }
}
#endif
