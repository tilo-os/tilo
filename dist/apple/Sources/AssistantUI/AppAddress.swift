import AssistantCore
import Foundation

/// What the app does with an address of its own that the system hands it: a pairing link from
/// Tilo's page (`HandedLink`), a live artifact or item link from iMessage / Universal Links
/// (`OpenLink`), or where a live activity or notification leads (`LiveLink`).
public enum AppAddress {
    @MainActor
    public static func open(
        _ address: URL,
        in model: AssistantModel,
        allowedHosts: Set<String> = OpenLink.allowedHosts(info: Bundle.main.infoDictionary)
    ) {
        if let words = HandedLink.words(in: address) {
            model.takeHanded(words)
        } else if let target = OpenLink.parse(address, allowedHosts: allowedHosts) {
            model.open(target)
        } else {
            LiveLink.open(address, in: model)
        }
    }

    /// Handle a Universal Link delivered via `NSUserActivity` (`NSUserActivityTypeBrowsingWeb`).
    @MainActor
    @discardableResult
    public static func continueActivity(
        _ activity: NSUserActivity,
        in model: AssistantModel,
        allowedHosts: Set<String> = OpenLink.allowedHosts(info: Bundle.main.infoDictionary)
    ) -> Bool {
        guard activity.activityType == NSUserActivityTypeBrowsingWeb,
              let url = activity.webpageURL,
              let target = OpenLink.parse(url, allowedHosts: allowedHosts)
        else { return false }
        model.open(target)
        return true
    }
}
