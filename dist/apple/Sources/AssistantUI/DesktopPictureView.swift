#if os(macOS)
import AppKit
import SwiftUI

/// The document draws the original image, including after a pinch. A click
/// never toggles the zoom or takes the user out of the review.
struct DesktopPictureView: NSViewRepresentable {
    let picture: CGImage
    let title: String
    let scale: CGFloat
    let zoom: CGFloat
    var selecting = false
    var region: CGRect?
    var chosen: ((CGRect) -> Void)?
    let magnify: (CGFloat) -> Void

    func makeNSView(context: Context) -> PictureScroll {
        PictureScroll(picture: picture, title: title)
    }

    func updateNSView(_ scroll: PictureScroll, context: Context) {
        scroll.magnifyImage = magnify
        scroll.selection(region, choosing: selecting, chosen: chosen)
        scroll.show(zoom: zoom, scale: scale)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: PictureScroll, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }
}

final class PictureScroll: NSScrollView {
    var magnifyImage: (CGFloat) -> Void = { _ in }
    private let canvas: PictureCanvas
    private var zoom: CGFloat = 1
    private var focus: CGPoint?

    init(picture: CGImage, title: String) {
        canvas = PictureCanvas(picture: picture, title: title)
        super.init(frame: .zero)
        contentView = PictureClip()
        drawsBackground = false
        hasVerticalScroller = true
        hasHorizontalScroller = true
        autohidesScrollers = true
        scrollerStyle = .overlay
        horizontalScrollElasticity = .none
        verticalScrollElasticity = .none
        documentView = canvas
    }

    required init?(coder: NSCoder) { nil }

    func selection(_ region: CGRect?, choosing: Bool, chosen: ((CGRect) -> Void)?) {
        canvas.chosen = chosen
        guard canvas.region != region || canvas.choosing != choosing else { return }
        canvas.region = region
        canvas.choosing = choosing
        canvas.needsDisplay = true
        window?.invalidateCursorRects(for: canvas)
    }

    func show(zoom: CGFloat, scale: CGFloat) {
        let size = CGSize(width: CGFloat(canvas.picture.width) * zoom / scale,
                          height: CGFloat(canvas.picture.height) * zoom / scale)
        let old = canvas.frame.size
        guard size != old else { return }
        let visible = contentView.bounds
        let point = focus ?? CGPoint(x: visible.width / 2, y: visible.height / 2)
        focus = nil
        self.zoom = zoom
        canvas.setFrameSize(size)
        canvas.needsDisplay = true
        if old.width > 0, old.height > 0 {
            // Keep the same part of the screenshot under the pinch or the centre.
            let x = (visible.minX + point.x) * size.width / old.width - point.x
            let y = (visible.minY + point.y) * size.height / old.height - point.y
            pan(to: CGPoint(x: x, y: y))
        }
        window?.invalidateCursorRects(for: canvas)
    }

    func pan(to point: CGPoint) {
        let proposed = NSRect(origin: point, size: contentView.bounds.size)
        let constrained = contentView.constrainBoundsRect(proposed)
        contentView.scroll(to: constrained.origin)
        reflectScrolledClipView(contentView)
    }

    override func magnify(with event: NSEvent) {
        let next = min(8, max(0.05, zoom * (1 + event.magnification)))
        guard next != zoom else { return }
        let cursor = contentView.convert(event.locationInWindow, from: nil)
        focus = CGPoint(x: cursor.x - contentView.bounds.minX, y: cursor.y - contentView.bounds.minY)
        magnifyImage(next)
    }
}

/// Centre smaller images on the display's pixel grid and constrain larger
/// ones to their edges using the system's normal scrolling behaviour.
private final class PictureClip: NSClipView {
    override func constrainBoundsRect(_ proposedBounds: NSRect) -> NSRect {
        var result = super.constrainBoundsRect(proposedBounds)
        guard let size = documentView?.frame.size else { return result }
        let scale = window?.backingScaleFactor ?? 1
        if size.width < result.width { result.origin.x = (size.width - result.width) / 2 }
        if size.height < result.height { result.origin.y = (size.height - result.height) / 2 }
        result.origin.x = (result.origin.x * scale).rounded() / scale
        result.origin.y = (result.origin.y * scale).rounded() / scale
        return result
    }
}

private final class PictureCanvas: NSView {
    let picture: CGImage
    private var drag: (start: CGPoint, origin: CGPoint)?
    var choosing = false {
        didSet { if !choosing { selectionStart = nil; draft = nil } }
    }
    var region: CGRect?
    var chosen: ((CGRect) -> Void)?
    private var selectionStart: CGPoint?
    private var draft: CGRect?
    override var isFlipped: Bool { true }

    init(picture: CGImage, title: String) {
        self.picture = picture
        super.init(frame: .zero)
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
        setAccessibilityLabel(title)
    }

    required init?(coder: NSCoder) { nil }

    override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.saveGState()
        context.interpolationQuality = convertToBacking(bounds).width == CGFloat(picture.width) ? .none : .high
        context.translateBy(x: 0, y: bounds.height)
        context.scaleBy(x: 1, y: -1)
        context.draw(picture, in: bounds)
        context.restoreGState()

        if let selection = draft ?? region {
            let area = selection.applying(.init(scaleX: bounds.width / CGFloat(picture.width),
                                                y: bounds.height / CGFloat(picture.height)))
            context.saveGState()
            context.setFillColor(NSColor.black.withAlphaComponent(0.54).cgColor)
            context.addRect(bounds)
            context.addRect(area)
            context.fillPath(using: .evenOdd)
            context.setStrokeColor(NSColor.white.cgColor)
            context.stroke(area, width: 1)
            context.restoreGState()
        }
    }

    override func resetCursorRects() {
        if choosing { addCursorRect(visibleRect, cursor: .crosshair) }
        else if !visibleRect.contains(bounds) { addCursorRect(visibleRect, cursor: .openHand) }
    }

    private func pixel(_ event: NSEvent) -> CGPoint {
        let position = convert(event.locationInWindow, from: nil)
        return CGPoint(x: min(1, max(0, position.x / bounds.width)) * CGFloat(picture.width),
                       y: min(1, max(0, position.y / bounds.height)) * CGFloat(picture.height))
    }

    override func mouseDown(with event: NSEvent) {
        if choosing {
            selectionStart = pixel(event)
            return
        }
        guard let scroll = enclosingScrollView, !visibleRect.contains(bounds) else { return }
        drag = (event.locationInWindow, scroll.contentView.bounds.origin)
        NSCursor.closedHand.set()
    }

    override func mouseDragged(with event: NSEvent) {
        if let start = selectionStart {
            let end = pixel(event)
            draft = CGRect(x: start.x, y: start.y, width: end.x - start.x, height: end.y - start.y).standardized
            needsDisplay = true
            return
        }
        guard let drag, let scroll = enclosingScrollView as? PictureScroll else { return }
        let point = event.locationInWindow
        scroll.pan(to: CGPoint(x: drag.origin.x + drag.start.x - point.x,
                               y: drag.origin.y - drag.start.y + point.y))
    }

    override func mouseUp(with event: NSEvent) {
        if selectionStart != nil {
            if let draft, draft.width >= 2, draft.height >= 2 { chosen?(draft) }
            selectionStart = nil
            draft = nil
            needsDisplay = true
            return
        }
        if drag != nil { NSCursor.openHand.set() }
        drag = nil
    }
}
#endif
