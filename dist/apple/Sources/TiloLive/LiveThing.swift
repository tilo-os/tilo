import Foundation
#if os(macOS)
import AppKit
public typealias LivePlatformView = NSView; public typealias LivePlatformImage = NSImage
#else
import UIKit
public typealias LivePlatformView = UIView; public typealias LivePlatformImage = UIImage
#endif

public struct LiveThing: Hashable, Sendable, Identifiable {
    public enum Content: Hashable, Sendable { case record(app: String, record: String), messageView(message: String, conversation: String) }
    public let id: String; public var title: String; public var content: Content
    public init(id: String, title: String, _ content: Content) { self.id = id; self.title = title; self.content = content }
    public init?(id: String, title: String, reference: String) {
        let p = reference.split(separator: ":", maxSplits: 2, omittingEmptySubsequences: false).map(String.init)
        guard p.count == 3, !p[1].isEmpty, !p[2].isEmpty else { return nil }
        switch p[0] {
        case "record": self.init(id: id, title: title, .record(app: p[1], record: p[2]))
        case "view": self.init(id: id, title: title, .messageView(message: p[1], conversation: p[2])); default: return nil
        }
    }
    public var reference: String { switch content { case .record(let a, let r): "record:\(a):\(r)"; case .messageView(let m, let c): "view:\(m):\(c)" } }
}

enum LiveWords: String {
    case loading = "live-loading", offline = "live-offline", failed = "live-failed", showLive = "live-show"
    case openInTilo = "live-open-in-tilo", tryAgain = "live-try-again", notOffered = "live-not-offered", cachedConnecting = "live-cached-connecting"
    var english: String {
        switch self {
        case .loading: "Opening…"; case .offline: "This device is not connected to your Tilo right now"; case .failed: "Tilo could not open this here"
        case .showLive: "Show live"; case .openInTilo: "Open in Tilo"; case .tryAgain: "Try again"
        case .notOffered: "This Tilo cannot show this yet"; case .cachedConnecting: "Cached · connecting…"
        }
    }
    var said: String { Bundle.main.localizedString(forKey: rawValue, value: english, table: nil) }
}

@MainActor func livePNGData(from image: LivePlatformImage) -> Data? {
    #if os(macOS)
    image.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:))?.representation(using: .png, properties: [:])
    #else
    image.pngData()
    #endif
}
@MainActor func liveImage(from pngData: Data) -> LivePlatformImage? {
    #if os(macOS)
    NSImage(data: pngData)
    #else
    UIImage(data: pngData)
    #endif
}
