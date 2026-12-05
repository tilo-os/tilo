#if os(macOS)
import SwiftUI

/// Each outline is in the source symbol's 24-unit view box, including its rounded strokes.
enum RosterSymbols {
    static func rect(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat, _ radius: CGFloat) -> Path {
        Path(roundedRect: CGRect(x: x, y: y, width: width, height: height), cornerRadius: radius, style: .circular)
    }

    private static func circle(_ x: CGFloat, _ y: CGFloat, _ r: CGFloat) -> Path {
        Path(ellipseIn: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r))
    }

    private static func symbol(_ paths: [String], _ elements: Path...) -> Path {
        var path = Path()
        for data in paths { path.addPath(SVGPath.path(data)) }
        for element in elements { path.addPath(element) }
        return path
    }

    static let outlines: [String: Path] = [
        "i-search": symbol(["m21 21-4.34-4.34"], circle(11, 11, 8)),
        "i-pl": symbol(["M9 3v18"], rect(3, 3, 18, 18, 2)),
        "i-pr": symbol(["M15 3v18"], rect(3, 3, 18, 18, 2)),
        "i-pen": symbol(["M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7", "M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"]),
        "i-plus": symbol(["M5 12h14", "M12 5v14"]),
        "i-x": symbol(["M18 6 6 18", "m6 6 12 12"]),
        "i-cr": SVGPath.path("m9 18 6-6-6-6"),
        "i-cl": SVGPath.path("m15 18-6-6 6-6"),
        "i-cd": SVGPath.path("m6 9 6 6 6-6"),
        "i-ud": symbol(["m7 15 5 5 5-5", "m7 9 5-5 5 5"]),
        "i-up": symbol(["m5 12 7-7 7 7", "M12 19V5"]),
        "i-mic": symbol(["M12 19v3", "M19 10v2a7 7 0 0 1-14 0v-2"], rect(9, 2, 6, 13, 3)),
        "i-reply": symbol(["M20 18v-2a4 4 0 0 0-4-4H4", "m9 17-5-5 5-5"]),
        "i-quote": symbol(["M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z", "M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"]),
        "i-copy": symbol(["M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"], rect(8, 8, 14, 14, 2)),
        "i-eye": symbol(["M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"], circle(12, 12, 3)),
        "i-eyeoff": symbol(["M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.8 10.8 0 0 1-1.444 2.49", "M14.084 14.158a3 3 0 0 1-4.242-4.242", "M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143", "m2 2 20 20"]),
        "i-check": SVGPath.path("M20 6 9 17l-5-5"),
        "i-clock": symbol(["M12 6v6l4 2"], circle(12, 12, 10)),
        "i-repeat": symbol(["m17 2 4 4-4 4", "M3 11v-1a4 4 0 0 1 4-4h14", "m7 22-4-4 4-4", "M21 13v1a4 4 0 0 1-4 4H3"]),
        "i-file": symbol(["M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z", "M14 2v5a1 1 0 0 0 1 1h5", "M10 9H8", "M16 13H8", "M16 17H8"]),
        "i-sheet": symbol(["M3 9L21 9", "M3 15L21 15", "M9 9L9 21", "M15 9L15 21"], rect(3, 3, 18, 18, 2)),
        "i-lock": symbol(["M7 11V7a5 5 0 0 1 10 0v4"], rect(3, 11, 18, 11, 2)),
        "i-shield": symbol(["M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z", "m9 12 2 2 4-4"]),
        "i-branch": symbol(["M15 6a9 9 0 0 0-9 9V3"], circle(18, 6, 3), circle(6, 18, 3)),
        "i-pr2": symbol(["M13 6h3a2 2 0 0 1 2 2v7", "M6 9L6 21"], circle(18, 18, 3), circle(6, 6, 3)),
        "i-max": symbol(["M15 3h6v6", "m21 3-7 7", "m3 21 7-7", "M9 21H3v-6"]),
        "i-monitor": symbol(["M8 21L16 21", "M12 17L12 21"], rect(2, 3, 20, 14, 2)),
        "i-term": symbol(["M12 19h8", "m4 17 6-6-6-6"]),
        "i-globe": symbol(["M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20", "M2 12h20"], circle(12, 12, 10)),
        "i-list": symbol(["M3 5h.01", "M3 12h.01", "M3 19h.01", "M8 5h13", "M8 12h13", "M8 19h13"]),
        "i-olist": symbol(["M11 5h10", "M11 12h10", "M11 19h10", "M4 4h1v5", "M4 9h2", "M6.5 20H3.4c0-1 2.6-1.925 2.6-3.5a1.5 1.5 0 0 0-2.6-1.02"]),
        "i-alarm": symbol(["M12 9v4l2 2", "M5 3 2 6", "m22 6-3-3", "M6.38 18.7 4 21", "M17.64 18.67 20 21"], circle(12, 13, 8)),
        "i-mail": symbol(["m22 7-8.991 5.727a2 2 0 0 1-2.009 0L2 7"], rect(2, 4, 20, 16, 2)),
    ]
}

/// The SVG's currentColor comes from the surrounding SwiftUI foreground style.
struct RosterIcon: View {
    let name: String
    let size: CGFloat
    let strokeWidth: CGFloat

    init(_ name: String, size: CGFloat = 16, strokeWidth: CGFloat? = nil) {
        self.name = name
        self.size = size
        self.strokeWidth = strokeWidth ?? (size == 12 ? 2 : 1.75)
    }

    @ViewBuilder
    var body: some View {
        switch name {
        case "tilo": RosterPresenceMark(.main, size: size)
        case "p-idle": RosterPresenceMark(.idle, size: size)
        case "p-wait": RosterPresenceMark(.waiting, size: size)
        case "p-block": RosterPresenceMark(.blocked, size: size)
        case "p-done": RosterPresenceMark(.done, size: size)
        default:
            let key = name.hasPrefix("i-") ? name : "i-" + name
            if let path = RosterSymbols.outlines[key] {
                path.applying(CGAffineTransform(scaleX: size / 24, y: size / 24))
                    .stroke(style: StrokeStyle(lineWidth: strokeWidth * size / 24, lineCap: .round, lineJoin: .round))
                    .frame(width: size, height: size)
                    .accessibilityHidden(true)
            }
        }
    }
}
#endif
