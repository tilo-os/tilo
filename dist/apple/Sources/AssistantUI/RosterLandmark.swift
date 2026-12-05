#if os(macOS)
import SwiftUI

private struct RosterBoundsKey: EnvironmentKey {
    static let defaultValue: (@MainActor (String, CGRect) -> Void)? = nil
}

private extension EnvironmentValues {
    var reportRosterBounds: (@MainActor (String, CGRect) -> Void)? {
        get { self[RosterBoundsKey.self] }
        set { self[RosterBoundsKey.self] = newValue }
    }
}

/// The offscreen renderer installs a receiver on the window it checks. Normal app windows
/// just display the content and do not track its geometry.
extension View {
    func rosterLandmark(_ name: String) -> some View {
        modifier(RosterLandmark(name: name))
    }

    package func observingRosterBounds(_ receiver: @escaping @MainActor (String, CGRect) -> Void) -> some View {
        coordinateSpace(.named("roster-window"))
            .environment(\.reportRosterBounds, receiver)
    }
}

private struct RosterLandmark: ViewModifier {
    let name: String
    @Environment(\.reportRosterBounds) private var report

    func body(content: Content) -> some View {
        if let report {
            content.onGeometryChange(for: CGRect.self) { geometry in
                geometry.frame(in: .named("roster-window"))
            } action: { bounds in
                report(name, bounds)
            }
        } else {
            content
        }
    }
}
#endif
