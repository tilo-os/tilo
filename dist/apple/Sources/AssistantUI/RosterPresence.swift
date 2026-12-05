#if os(macOS)
import SwiftUI

enum RosterPresence {
    case main, mainWorking, idle, thinking, working, waiting, blocked, done

    fileprivate var colors: (surface: Color, mark: Color) {
        switch self {
        case .main, .mainWorking: (RosterColor.main, RosterColor.mainInk)
        case .idle: (RosterColor.tile, RosterColor.ink3)
        case .thinking, .working: (RosterColor.tile, RosterColor.ink)
        case .waiting: (RosterColor.accentSolid, RosterColor.accentOn)
        case .blocked: (RosterColor.warnTint, RosterColor.warn)
        case .done: (.clear, RosterColor.ink3)
        }
    }
}

enum RosterSize {
    case regular, m, s, x, l

    fileprivate var metrics: (side: CGFloat, radius: CGFloat, mark: CGFloat) {
        switch self {
        case .regular: (34, 10, 20)
        case .m: (28, 8, 17)
        case .s: (20, 6, 13)
        case .x: (16, 5, 11)
        case .l: (44, 13, 26)
        }
    }
}

struct RosterTile: View {
    let state: RosterPresence
    let size: RosterSize

    init(_ state: RosterPresence, size: RosterSize = .regular) {
        self.state = state
        self.size = size
    }

    var body: some View {
        let metrics = size.metrics
        let tile = RoundedRectangle(cornerRadius: metrics.radius, style: .circular)
        RosterPresenceMark(state, size: metrics.mark)
            .foregroundStyle(state.colors.mark)
            .frame(width: metrics.side, height: metrics.side)
            .background(state.colors.surface, in: tile)
            .overlay {
                if state == .done { tile.strokeBorder(RosterColor.border, lineWidth: 1) }
            }
            .accessibilityHidden(true)
    }
}

private enum RosterMotion {
    // The slabs, wings and live dots share a timeline, as they do in one document.
    private static let start = Date.now
    static let sway = UnitCurve.bezier(startControlPoint: .init(x: 0.45, y: 0), endControlPoint: .init(x: 0.55, y: 1))
    static let think = UnitCurve.bezier(startControlPoint: .init(x: 0.42, y: 0), endControlPoint: .init(x: 0.58, y: 1))
    static let halo = UnitCurve.bezier(startControlPoint: .zero, endControlPoint: .init(x: 0.58, y: 1))

    static func elapsed(at date: Date) -> Double {
        max(0, date.timeIntervalSince(start))
    }

    /// CSS applies the timing curve separately between each pair of keyframes.
    static func thereAndBack(_ t: Double, period: Double, curve: UnitCurve) -> Double {
        let phase = t.truncatingRemainder(dividingBy: period) / period
        return phase < 0.5 ? curve.value(at: phase * 2) : 1 - curve.value(at: (phase - 0.5) * 2)
    }
}

/// A bare presence glyph inherits the current foreground, including inside task rows and chips.
struct RosterPresenceMark: View {
    let state: RosterPresence
    let size: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ state: RosterPresence, size: CGFloat) {
        self.state = state
        self.size = size
    }

    var body: some View {
        Group {
            if !reduceMotion && (state == .working || state == .mainWorking || state == .thinking) {
                TimelineView(.animation) { time in
                    mark(elapsed: RosterMotion.elapsed(at: time.date))
                }
            } else {
                mark(elapsed: nil)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private static let leftWing = SVGPath.path("M10.98 31.85Q10.98 27.97 14.4 26.12L20.26 22.97Q24.84 20.51 24.84 25.71L24.84 74.29Q24.84 79.49 20.26 77.03L14.4 73.88Q10.98 72.03 10.98 68.15Z")
    private static let rightWing = SVGPath.path("M89.02 31.85Q89.02 27.97 85.6 26.12L79.74 22.97Q75.16 20.51 75.16 25.71L75.16 74.29Q75.16 79.49 79.74 77.03L85.6 73.88Q89.02 72.03 89.02 68.15Z")
    private static let mainBody = RosterSymbols.rect(29, 16, 42, 68, 6)
    private static let idle = [
        RosterSymbols.rect(2.5, 7.2, 3, 5.6, 1.5),
        RosterSymbols.rect(7.1, 4.75, 5.8, 10.5, 1.9),
        RosterSymbols.rect(14.5, 7.2, 3, 5.6, 1.5),
    ]
    private static let work = [
        RosterSymbols.rect(2.5, 5.7, 3, 8.6, 1.5),
        RosterSymbols.rect(7.1, 3, 5.8, 14, 1.9),
        RosterSymbols.rect(14.5, 5.7, 3, 8.6, 1.5),
    ]
    private static let leftPause = RosterSymbols.rect(5.4, 4.4, 3.6, 11.2, 1.8)
    private static let rightPause = RosterSymbols.rect(11, 4.4, 3.6, 11.2, 1.8)
    private static let block = RosterSymbols.rect(3.2, 8, 13.6, 4, 2)
    private static let check = SVGPath.path("M4.6 10.6 8.4 14.3 15.4 6.2")

    private func mark(elapsed: Double?) -> some View {
        let main = state == .main || state == .mainWorking
        let scale = size / (main ? 100 : 20)
        let transform = CGAffineTransform(scaleX: scale, y: scale)
        // Negative CSS delays advance the left wing 0.65s and the right wing 1.95s.
        // With animations disabled their CSS translateY values remain in force.
        let travel = main ? 10.0 : 2.4
        let left = elapsed.map { travel * (1 - 2 * RosterMotion.thereAndBack($0 + 0.65, period: 2.6, curve: RosterMotion.sway)) } ?? -travel
        let right = -left
        return ZStack {
            switch state {
            case .main, .mainWorking:
                Self.leftWing.applying(transform).fill().opacity(0.56)
                    .offset(y: state == .mainWorking ? left * scale : 0)
                Self.rightWing.applying(transform).fill().opacity(0.56)
                    .offset(y: state == .mainWorking ? right * scale : 0)
                Self.mainBody.applying(transform).fill()
            case .idle, .thinking:
                let pulse = elapsed.map { 0.4 + 0.6 * RosterMotion.thereAndBack($0, period: 2.2, curve: RosterMotion.think) } ?? 1
                Self.idle[0].applying(transform).fill().opacity(state == .thinking ? 0.26 : 1)
                Self.idle[1].applying(transform).fill().opacity(pulse)
                Self.idle[2].applying(transform).fill().opacity(state == .thinking ? 0.26 : 1)
            case .working:
                Self.work[0].applying(transform).fill().offset(y: left * scale)
                Self.work[1].applying(transform).fill()
                Self.work[2].applying(transform).fill().offset(y: right * scale)
            case .waiting:
                Self.leftPause.applying(transform).fill()
                Self.rightPause.applying(transform).fill()
            case .blocked:
                Self.block.applying(transform).fill()
            case .done:
                Self.check.applying(transform)
                    .stroke(style: StrokeStyle(lineWidth: 2.2 * scale, lineCap: .round, lineJoin: .round))
            }
        }
    }
}

struct RosterLiveDot: View {
    var size: CGFloat = 7
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Circle()
            .fill(RosterColor.live)
            .overlay {
                if !reduceMotion {
                    TimelineView(.animation) { time in
                        let elapsed = RosterMotion.elapsed(at: time.date)
                        let phase = elapsed.truncatingRemainder(dividingBy: 2.6) / 2.6
                        let position = RosterMotion.halo.value(at: phase)
                        Circle().fill(RosterColor.live)
                            .scaleEffect(0.6 + 1.3 * position)
                            .opacity(0.55 * (1 - position))
                    }
                }
            }
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

struct RosterCursor: View {
    private static let path = SVGPath.path("M1.2 1.2v14.6l3.7-3.4 2.5 5.9 2.3-1-2.5-5.8h5.1z")

    var body: some View {
        Self.path.fill(RosterColor.cursor)
            .overlay {
                Self.path.stroke(RosterColor.cursorEdge, style: StrokeStyle(lineWidth: 1.1, lineJoin: .round))
            }
            .frame(width: 15, height: 20)
            .shadow(color: .black.opacity(0.35), radius: 1.5, y: 1)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}
#endif
