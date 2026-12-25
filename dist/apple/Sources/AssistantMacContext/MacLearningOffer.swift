#if os(macOS)
import AssistantCore
import Foundation
import TiloLive

/// The signed host binds a single offer to the current saved version. Match
/// all device watermarks as well, including other devices that were not pending.
struct MacLearningOffer {
    let value: FullAnalysisReview
    let displayed: MacLearningReview
    let revisions: [String: String]
    let deviceID: String

    static func pending(_ status: DeviceContextStatusDTO, retryFailedProfile: Bool = false) -> DeviceContextSummaryDTO? {
        let check = MacContextScope.check(status)
        guard status.devices.count == 1, status.hasContext, status.distillationPending, !status.briefingReady, status.retryId == nil,
              (check == nil && status.distillationStage == "failed") ||
              (check == .unfinished && status.distillationStage == nil),
              status.devices.allSatisfy({ !$0.contentHash.isEmpty && $0.contentHash != "uploading" }) else { return nil }
        let pending = status.devices.filter(\.distillationPending)
        guard pending.count == 1, let device = pending.first, !device.presentSources.isEmpty else { return nil }
        if retryFailedProfile {
            guard status.distillationStage == "failed", device.distilledHash.isEmpty,
                  device.distilledAtMs == 0, device.distilledFactsCount == 0 else { return nil }
        }
        return device
    }

    init?(_ value: FullAnalysisReview, status: DeviceContextStatusDTO) {
        let sources = value.enabledSources.compactMap(MacContextSource.init(rawValue:))
        guard let device = Self.pending(status, retryFailedProfile: value.retryFailedProfile),
              device.updatedAtMs == value.recordedAtMs,
              sources.count == value.enabledSources.count,
              Set(device.enabledSources) == Set(value.enabledSources) else { return nil }
        self.value = value
        deviceID = device.deviceId
        revisions = MacContextScope.revisions(status)
        displayed = MacLearningReview(generation: value.generation,
            recorded: Date(timeIntervalSince1970: Double(value.recordedAtMs) / 1000),
            expires: Date(timeIntervalSince1970: Double(value.expiresAtMs) / 1000),
            parts: value.parts, sources: sources, model: value.model,
            destination: value.destination, dayLimitMicros: value.dayLimitMicros, retryFailedProfile: value.retryFailedProfile)
    }

    func matches(_ status: DeviceContextStatusDTO) -> Bool {
        guard let pending = Self.pending(status, retryFailedProfile: value.retryFailedProfile),
              pending.deviceId == deviceID else { return false }
        return Set(pending.enabledSources) == Set(value.enabledSources) && revisions == MacContextScope.revisions(status)
    }
}
#endif
