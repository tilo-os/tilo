#if os(macOS)
import AppKit
import Carbon.HIToolbox
import OSLog

extension DesktopCommand {
    var letter: String? {
        switch self {
        case .main: "c"
        case .newChat: "n"
        case .recent: "h"
        case .artifact: "l"
        case .live: "j"
        case .assistant: "a"
        default: nil
        }
    }

    var keyCode: Int? {
        switch self {
        case .ask, .capture: kVK_Space
        case .main: kVK_ANSI_C
        case .newChat: kVK_ANSI_N
        case .recent: kVK_ANSI_H
        case .artifact: kVK_ANSI_L
        case .live: kVK_ANSI_J
        case .assistant: kVK_ANSI_A
        default: nil
        }
    }

    func hint(extraControl: Bool) -> String? {
        let prefix = extraControl ? "⌃ ⌥ " : "⌥ "
        switch self {
        case .ask: return prefix + "Space"
        case .capture: return prefix + "⇧ Space"
        case .talk: return "Hold " + prefix + "Space"
        default: return letter.map { "⌥ " + $0.uppercased() }
        }
    }
}

/// Only the registered combinations reach the app. No keyboard tap, event monitor
/// over other apps, or Accessibility permission is needed.
@MainActor
final class DesktopKeys {
    private static let signature: OSType = 0x54494C4F
    private static weak var current: DesktopKeys?
    static let preference = "DesktopGlobalLetterKeys"
    private var hotKeys: [DesktopCommand: EventHotKeyRef] = [:]
    private var handler: EventHandlerRef?
    private var held: Task<Void, Never>?
    private var pressed: Set<DesktopCommand> = []
    private var startedVoice = false
    var run: (DesktopCommand) -> Void = { _ in }
    var release: () -> Void = {}

    func install(for layer: DesktopLayer) {
        remove()
        Self.current = self
        var types = [
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased)),
        ]
        defer {
            let logger = Logger(subsystem: "so.tilo.assistant", category: "DesktopKeys")
            let ask = layer.unavailable.contains(.ask) ? "in use" : DesktopCommand.ask.hint(extraControl: layer.extraControl) ?? ""
            let capture = layer.unavailable.contains(.capture) ? "in use" : DesktopCommand.capture.hint(extraControl: layer.extraControl) ?? ""
            logger.notice("Ask \(ask, privacy: .public), capture \(capture, privacy: .public)")
        }
        let installed = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            guard let event else { return OSStatus(eventNotHandledErr) }
            var key = EventHotKeyID()
            let status = GetEventParameter(event, EventParamName(kEventParamDirectObject),
                EventParamType(typeEventHotKeyID), nil, MemoryLayout<EventHotKeyID>.size, nil, &key)
            let down = GetEventKind(event) == UInt32(kEventHotKeyPressed)
            let signature = key.signature
            let identifier = Int(key.id)
            guard status == noErr else { return status }
            return MainActor.assumeIsolated {
                guard signature == DesktopKeys.signature, let command = DesktopCommand(rawValue: identifier),
                      let keys = DesktopKeys.current else { return OSStatus(eventNotHandledErr) }
                keys.receive(command, down: down)
                return noErr
            }
        }, types.count, &types, nil, &handler)
        let commands = DesktopCommand.allCases.filter { $0.keyCode != nil && ($0.letter == nil || layer.openLetterKeys) }
        layer.unavailable = []
        layer.extraControl = false
        guard installed == noErr else { layer.unavailable = Set(commands); return }
        // Keep the advertised Space shortcuts as a pair when either is already taken.
        let ask = register(.ask, flags: optionKey)
        let capture = register(.capture, flags: optionKey | shiftKey)
        if !ask || !capture {
            unregister(.ask)
            unregister(.capture)
            let otherAsk = register(.ask, flags: optionKey | controlKey)
            let otherCapture = register(.capture, flags: optionKey | controlKey | shiftKey)
            if otherAsk && (otherCapture || !ask) {
                layer.extraControl = true
                if !otherCapture { layer.unavailable.insert(.capture) }
            } else {
                unregister(.ask)
                unregister(.capture)
                if !register(.ask, flags: optionKey) { layer.unavailable.insert(.ask) }
                if !register(.capture, flags: optionKey | shiftKey) { layer.unavailable.insert(.capture) }
            }
        }
        for command in commands where command.letter != nil {
            if !register(command, flags: optionKey) { layer.unavailable.insert(command) }
        }
    }

    private func unregister(_ command: DesktopCommand) {
        if let key = hotKeys.removeValue(forKey: command) { UnregisterEventHotKey(key) }
    }

    private func register(_ command: DesktopCommand, flags: Int) -> Bool {
        guard let code = command.keyCode else { return false }
        let key = EventHotKeyID(signature: Self.signature, id: UInt32(command.rawValue))
        var reference: EventHotKeyRef?
        let status = RegisterEventHotKey(UInt32(code), UInt32(flags), key, GetApplicationEventTarget(), 0, &reference)
        if status == noErr, let reference {
            hotKeys[command] = reference
            return true
        }
        return false
    }

    func receive(_ command: DesktopCommand, down: Bool) {
        if down {
            guard pressed.insert(command).inserted else { return }
            if command != .ask { run(command); return }
            held = Task { [weak self] in
                do { try await Task.sleep(for: .milliseconds(280)) } catch { return }
                guard let self, self.pressed.contains(.ask) else { return }
                self.startedVoice = true
                self.run(.talk)
            }
        } else {
            guard pressed.remove(command) != nil, command == .ask else { return }
            held?.cancel()
            held = nil
            let finish = startedVoice
            startedVoice = false
            if finish { release() } else { run(.ask) }
        }
    }

    func remove() {
        held?.cancel()
        held = nil
        startedVoice = false
        pressed.removeAll()
        hotKeys.values.forEach { UnregisterEventHotKey($0) }
        hotKeys.removeAll()
        if let handler { RemoveEventHandler(handler) }
        handler = nil
        if Self.current === self { Self.current = nil }
    }

    isolated deinit { remove() }
}
#endif
