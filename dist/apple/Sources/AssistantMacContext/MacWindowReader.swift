#if os(macOS)
@preconcurrency import ApplicationServices
import Foundation

/// Read-only, on-demand accessibility for the same window that Core Graphics
/// identified. No observers, input injection, app activation or focus changes.
package enum MacWindowReader {
    package static var allowed: Bool { AXIsProcessTrusted() }

    @MainActor package static func requestAccess() {
        let prompt = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        _ = AXIsProcessTrustedWithOptions([prompt: true] as CFDictionary)
    }

    package static func read(_ window: CaptureWindow) async -> MacWindowReading {
        guard window.eligible, !window.protected else { return .protected }
        guard allowed else { return .permission }
        let deadline = ContinuousClock.now.advanced(by: .milliseconds(window.primary ? 320 : 690))
        let job = Task.detached(priority: .userInitiated) { () -> MacWindowReading in
            guard !Task.isCancelled else { return .unavailable }
            let tree = AccessibilityTree(owner: window.owner, deadline: deadline)
            guard let (root, title) = tree.root(matching: window) else {
                return .now >= deadline ? .timedOut : .unavailable
            }
            // When Screen Recording is off, CG omits an app's window title.
            // Use the title of the one unambiguous AX match in that case.
            guard !CaptureWindow.privateTitle(title) else { return .protected }
            let matched = CaptureWindow(id: window.id, owner: window.owner, application: window.application,
                                        title: title.isEmpty ? window.title : title, bundle: window.bundle,
                                        frame: window.frame, primary: window.primary)
            var scoped = matched
            scoped.exposed = window.exposed
            let result = WindowOutline.read(window: scoped, source: tree, root: root, until: deadline)
            guard !Task.isCancelled, allowed else { return .permission }
            guard tree.unchanged(root, title: title, frame: window.frame) else {
                return result.blocksImage ? .protected : .unavailable
            }
            return result
        }
        return await withTaskCancellationHandler(operation: { await job.value }, onCancel: { job.cancel() })
    }

    /// Public AX window attributes have no portable CG window number. Require
    /// an unambiguous owner, frame and compatible title. Never pick the first
    /// window in another application's list just because it has focus.
    static func match(_ window: CaptureWindow, candidates: [(frame: CGRect, title: String)]) -> Int? {
        let sameBounds = candidates.indices.filter { window.frame.isClose(to: candidates[$0].frame) }
        let title = window.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let exact = sameBounds.filter { !title.isEmpty && candidates[$0].title == title }
        if exact.count == 1 { return exact[0] }
        guard sameBounds.count == 1, let index = sameBounds.first,
              title.isEmpty || candidates[index].title.isEmpty else { return nil }
        return index
    }
}

private struct AccessibilityTree: WindowTreeSource {
    typealias Node = AXUIElement
    let owner: pid_t
    let deadline: ContinuousClock.Instant
    private var stopped: Bool { Task.isCancelled || .now >= deadline }

    func root(matching window: CaptureWindow) -> (AXUIElement, String)? {
        let app = AXUIElementCreateApplication(window.owner)
        guard configure(app),
              let windows = elements(app, attribute: kAXWindowsAttribute, limit: 65),
              windows.count <= 64 else { return nil }
        var roots = [AXUIElement]()
        var candidates = [(frame: CGRect, title: String)]()
        for candidate in windows {
            guard !stopped else { return nil }
            guard configure(candidate),
                  let data = attributes(candidate, [kAXPositionAttribute, kAXSizeAttribute,
                                                    kAXMinimizedAttribute, kAXRoleAttribute]),
                  data[2] as? Bool != true, data[3] as? String == kAXWindowRole,
                  let frame = frame(data[0], data[1]), window.frame.isClose(to: frame) else { continue }
            guard let titles = attributes(candidate, [kAXTitleAttribute]) else { return nil }
            let title = (titles[0] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            roots.append(candidate)
            candidates.append((frame, title))
        }
        guard let index = MacWindowReader.match(window, candidates: candidates) else { return nil }
        return (roots[index], candidates[index].title)
    }

    func unchanged(_ node: AXUIElement, title: String, frame expected: CGRect) -> Bool {
        // Reserve one bounded final request even when the walk hit its limit.
        let check = Self(owner: owner, deadline: .now.advanced(by: .milliseconds(55)))
        guard check.configure(node),
              let data = check.attributes(node, [kAXTitleAttribute, kAXPositionAttribute,
                                                 kAXSizeAttribute, kAXMinimizedAttribute]),
              data[3] as? Bool != true, let frame = frame(data[1], data[2]), expected.isClose(to: frame)
            else { return false }
        return (data[0] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines) == title
    }

    /// AX sets timeouts per element. A slow or crashed app must never block
    /// the panel, or delay context for another app.
    private func configure(_ element: AXUIElement) -> Bool {
        guard !stopped else { return false }
        var pid: pid_t = 0
        return AXUIElementGetPid(element, &pid) == .success && pid == owner &&
            AXUIElementSetMessagingTimeout(element, 0.035) == .success
    }

    func info(_ node: AXUIElement) -> WindowElement? {
        guard configure(node),
              let data = attributes(node, [kAXRoleAttribute, kAXSubroleAttribute,
                                            kAXPositionAttribute, kAXSizeAttribute,
                                            kAXHiddenAttribute, "AXProtectedContent", kAXSelectedAttribute,
                                            kAXIdentifierAttribute, kAXTitleAttribute, kAXDescriptionAttribute,
                                            kAXFocusedAttribute, "AXInvalid"]),
              let role = data[0] as? String else { return nil }
        return WindowElement(role: role, subrole: data[1] as? String ?? "",
                             label: data[8] as? String ?? "", detail: data[9] as? String ?? "",
                             identifier: data[7] as? String ?? "", bounds: frame(data[2], data[3]),
                             hidden: data[4] as? Bool == true, protected: data[5] as? Bool == true,
                             selected: data[6] as? Bool == true, focused: data[10] as? Bool == true,
                             invalid: data[11] as? Bool == true || data[11] as? String == "true")
    }

    func content(_ node: AXUIElement, of element: WindowElement) -> WindowContent {
        guard !element.skip, !stopped else { return WindowContent(values: []) }
        if element.role == kAXTextAreaRole || element.role == kAXTextFieldRole {
            // Read one visible slice centered on the selection. Never fetch a
            // text area's complete backing document, even as a fallback.
            if let data = attributes(node, [kAXVisibleCharacterRangeAttribute, kAXSelectedTextRangeAttribute]),
               let visible = textRange(data[0]) {
                let slice = WindowContent.region(visible: visible, selected: textRange(data[1]), limit: 6 * 1_024)
                if let text = string(node, in: slice.read) {
                    return WindowContent(values: [text], selection: slice.selection,
                                         partial: slice.read != visible || text.utf16.count < slice.read.length)
                }
                return WindowContent(values: [], partial: true)
            }
            if element.role == kAXTextAreaRole { return WindowContent(values: [], partial: true) }
        }
        return WindowContent(values: values(node, of: element))
    }

    func values(_ node: AXUIElement, of element: WindowElement) -> [String] {
        guard !element.skip, !stopped else { return [] }
        switch element.role {
        case "AXWebArea":
            // Only a displayed page address. Discard credentials, query and fragment.
            guard let data = attributes(node, [kAXURLAttribute]), let url = data[0] as? URL,
                  let clean = MacContextScrubber.sanitizeURL(url.absoluteString) else { return [] }
            return [clean.domain + clean.path]
        case kAXStaticTextRole, kAXTextFieldRole, kAXComboBoxRole, kAXPopUpButtonRole, kAXRadioButtonRole,
             kAXCheckBoxRole, kAXSliderRole, "AXHeading", "AXLink", "AXCell":
            guard let data = attributes(node, [kAXValueAttribute]) else { return [] }
            if let text = data[0] as? String { return [text] }
            if let number = data[0] as? NSNumber {
                if [kAXRadioButtonRole, kAXCheckBoxRole].contains(element.role) {
                    return [number.boolValue ? "On" : "Off"]
                }
                return [number.stringValue]
            }
            return []
        default: return []
        }
    }

    func children(_ node: AXUIElement, limit: Int) -> [AXUIElement] {
        if let visible = elements(node, attribute: kAXVisibleChildrenAttribute, limit: limit) { return visible }
        return elements(node, attribute: kAXChildrenAttribute, limit: limit) ?? []
    }

    private func elements(_ node: AXUIElement, attribute: String, limit: Int) -> [AXUIElement]? {
        var list: CFArray?
        guard !stopped,
              AXUIElementCopyAttributeValues(node, attribute as CFString, 0, limit, &list) == .success,
              let items = list as? [AnyObject] else { return nil }
        return items.compactMap { item in
            guard CFGetTypeID(item) == AXUIElementGetTypeID() else { return nil }
            return (item as! AXUIElement)
        }
    }

    private func attributes(_ node: AXUIElement, _ names: [String]) -> [AnyObject]? {
        var result: CFArray?
        guard !stopped,
              AXUIElementCopyMultipleAttributeValues(node, names as CFArray, [], &result) == .success,
              let values = result as? [AnyObject], values.count == names.count else { return nil }
        return values
    }

    private func textRange(_ value: AnyObject) -> NSRange? {
        var range = CFRange()
        guard let ax = axValue(value, type: .cfRange), AXValueGetValue(ax, .cfRange, &range),
              range.location >= 0, range.length > 0, range.length <= Int.max - range.location else { return nil }
        return NSRange(location: range.location, length: range.length)
    }

    private func string(_ node: AXUIElement, in range: NSRange) -> String? {
        var reading = CFRange(location: range.location, length: range.length)
        guard !stopped, let request = AXValueCreate(.cfRange, &reading) else { return nil }
        var result: CFTypeRef?
        guard AXUIElementCopyParameterizedAttributeValue(node, kAXStringForRangeParameterizedAttribute as CFString,
                                                         request, &result) == .success else { return nil }
        return result as? String
    }

    private func axValue(_ value: AnyObject, type: AXValueType) -> AXValue? {
        guard CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
        let ax = value as! AXValue
        return AXValueGetType(ax) == type ? ax : nil
    }

    private func frame(_ position: AnyObject, _ size: AnyObject) -> CGRect? {
        guard let location = axValue(position, type: .cgPoint),
              let dimensions = axValue(size, type: .cgSize) else { return nil }
        var p = CGPoint.zero
        var s = CGSize.zero
        guard AXValueGetValue(location, .cgPoint, &p), AXValueGetValue(dimensions, .cgSize, &s),
              p.x.isFinite, p.y.isFinite, s.width > 0, s.height > 0, s.width.isFinite, s.height.isFinite else { return nil }
        return CGRect(origin: p, size: s)
    }
}
#endif
