#if os(macOS)
import AssistantMacContext
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

extension WindowSnapshot {
    struct ReviewedImage: Sendable {
        let data: Data
        let pixelSize: CGSize
        /// Original native pixels, measured from the upper left of the window.
        let region: CGRect
        let originalSize: CGSize
    }

    /// Retain the immutable original for zoom and derive the tile directly.
    /// No encoded image is required until the person chooses to share one.
    struct Frame: Sendable {
        let original: CGImage
        let thumbnail: CGImage?
        var bounds: CGRect { CGRect(x: 0, y: 0, width: original.width, height: original.height) }

        init(_ original: CGImage) {
            self.original = original
            thumbnail = Self.resized(original, longEdge: 192)
        }

        init?(png: Data) {
            guard let source = CGImageSourceCreateWithData(png as CFData, nil),
                  let original = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return nil }
            self.init(original)
        }

        private static func resized(_ image: CGImage, longEdge: Int) -> CGImage? {
            let edge = max(image.width, image.height)
            guard edge > longEdge else { return image }
            let w = max(1, image.width * longEdge / edge), h = max(1, image.height * longEdge / edge)
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let context = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8,
                                          bytesPerRow: 0, space: space,
                                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
            context.interpolationQuality = .high
            context.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            return context.makeImage()
        }

        /// A malformed or empty crop is an error. It must never select the full
        /// window by accident. Round inward to keep every pixel inside Review.
        func region(_ requested: CGRect?) throws -> CGRect {
            guard let requested else { return bounds }
            guard !requested.isEmpty, !requested.isInfinite, bounds.contains(requested) else {
                throw Failure.unavailable
            }
            let x = ceil(requested.minX), y = ceil(requested.minY)
            let width = floor(requested.maxX) - x, height = floor(requested.maxY) - y
            guard width >= 1, height >= 1 else { throw Failure.unavailable }
            return CGRect(x: x, y: y, width: width, height: height)
        }

        func cropped(to requested: CGRect?) throws -> CGImage {
            let crop = try region(requested)
            if crop == bounds { return original }
            guard let image = original.cropping(to: crop) else { throw Failure.capture }
            return image
        }

        func thumbnail(region: CGRect) -> CGImage? {
            guard let content = try? cropped(to: region) else { return nil }
            return Self.resized(content, longEdge: 192)
        }

        @concurrent func recognize(region: CGRect?, window: CaptureWindow) async -> MacWindowReading {
            guard !Task.isCancelled, let content = try? cropped(to: region),
                  let image = Self.resized(content, longEdge: 1_280) else { return .unavailable }
            return MacWindowReader.recognize(image, in: window)
        }

        @concurrent func attachmentPNG(region: CGRect?) async throws -> Data {
            try Task.checkCancellation()
            let data = try Self.encode(cropped(to: region), type: .png)
            try Task.checkCancellation()
            return data
        }

        @concurrent func reviewedImage(region requested: CGRect?) async throws -> ReviewedImage {
            try Task.checkCancellation()
            let region = try region(requested)
            let content = try cropped(to: region)
            // Crop before resampling. Pixels outside the approved boundary
            // must not bleed into the scaled image, even at its outer edge.
            var edge = min(1_280, max(content.width, content.height))
            while edge > 0 {
                try Task.checkCancellation()
                guard let image = Self.resized(content, longEdge: edge) else { throw Failure.capture }
                for quality in [0.84, 0.65, 0.45] {
                    try Task.checkCancellation()
                    let data = try Self.encode(image, type: .jpeg, quality: quality)
                    if data.count <= 192 * 1_024 {
                        try Task.checkCancellation()
                        return ReviewedImage(data: data, pixelSize: CGSize(width: image.width, height: image.height),
                                             region: region, originalSize: bounds.size)
                    }
                }
                if edge <= 320 { break }
                edge = max(320, edge * 3 / 4)
            }
            throw Failure.capture
        }

        private static func encode(_ image: CGImage, type: UTType, quality: Double? = nil) throws -> Data {
            let bytes = NSMutableData()
            guard let destination = CGImageDestinationCreateWithData(bytes, type.identifier as CFString, 1, nil)
                else { throw Failure.capture }
            var options: [CFString: Any] = [:]
            if let quality { options[kCGImageDestinationLossyCompressionQuality] = quality }
            CGImageDestinationAddImage(destination, image, options as CFDictionary)
            guard CGImageDestinationFinalize(destination), bytes.length > 0 else { throw Failure.capture }
            return bytes as Data
        }
    }
}
#endif
