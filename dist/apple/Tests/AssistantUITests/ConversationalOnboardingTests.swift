#if os(macOS)
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import XCTest

@MainActor
final class ConversationalOnboardingTests: XCTestCase {
    private func until(_ holds: () -> Bool) async throws {
        for _ in 0..<200 where !holds() { try await Task.sleep(for: .milliseconds(5)) }
    }

    private func makeModel(_ setup: (inout MemorySource.Content) -> Void) -> (MemorySource, AssistantModel) {
        var content = MemorySource.Content(); setup(&content)
        let source = MemorySource(content)
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        return (source, model)
    }

    func testSetupFunnelStateTransitionsIntroHandoffProfilesAndSignOut() async throws {
        let def = Supervision.Profile(id: "default", name: "Default", isDefault: true, workspaceCount: 1)
        let (source, model) = makeModel {
            $0.session = .pairing; $0.setup = .findingAssistant; $0.offered = Drawing.models
            $0.supervision.learned = [Supervision.Learned(id: "f1", text: "Prefers brief replies.", confirmed: true)]
            $0.supervision.profiles = [def]; $0.supervision.activeProfile = def
        }
        try await until { model.session == .pairing }

        source.set(.signedIn(Drawing.person))
        try await until { model.person == Drawing.person && model.showsSetupFunnel }
        source.set(.needsProvider(Drawing.providers))
        try await until { model.setup == .needsProvider(Drawing.providers) }
        XCTAssertEqual(model.setupStepIndex, 2)

        source.set(.ready); source.set(day: PersonDay(zone: "Europe/Berlin", intro: .going))
        try await until { model.isInSetupProcess }
        XCTAssertTrue(model.showsSetupFunnel && model.introStarting && model.setupStepIndex == 3)

        model.pauseIntro(); try await until { model.day?.intro == .paused }
        XCTAssertFalse(model.showsSetupFunnel || model.introStarting)

        model.startIntro(); try await until { model.day?.intro == .going }
        XCTAssertTrue(model.showsSetupFunnel)

        model.finishIntro(); try await until { model.day?.intro == .done }
        XCTAssertFalse(model.showsSetupFunnel || model.introStarting)
        for intro in [DayIntro.notStarted, .paused, .done, .unknown] {
            source.set(day: PersonDay(zone: "Europe/Berlin", intro: intro))
            try await until { model.day?.intro == intro }
            XCTAssertFalse(model.introStarting)
        }

        let created = await model.createProfile(name: "Work")
        XCTAssertTrue(created)
        try await until { model.supervision.activeProfile?.name == "Work" && model.isInSetupProcess }
        XCTAssertTrue(model.supervision.learned.isEmpty)
        model.signOut()
        XCTAssertNil(model.day); XCTAssertFalse(model.introStarting)
    }

    func testLinkAndChooseModelClearStateDeterministicallyOnFailureAndSuccessWithoutTimers() async throws {
        let (_, model) = makeModel { $0.session = .signedIn(Drawing.person); $0.setup = .needsProvider(Drawing.providers); $0.offered = Drawing.models }
        try await until { model.conversation(.main).isLoaded && model.setup == .needsProvider(Drawing.providers) }
        XCTAssertFalse(model.isLinkingProvider || model.isChoosingModel)

        let linkFailed = await model.link("unknown-provider", key: Secret("made-up-key"))
        XCTAssertTrue(!linkFailed && !model.isLinkingProvider && model.problem != nil)

        let linked = await model.link("anthropic", key: Secret("made-up-key"))
        XCTAssertTrue(linked)
        try await until { model.setup == .needsModel(Drawing.models) && !model.isLinkingProvider }
        XCTAssertTrue(model.setup == .needsModel(Drawing.models) && !model.isLinkingProvider)

        let chooseFailed = await model.chooseModel("missing/model")
        XCTAssertTrue(!chooseFailed && !model.isChoosingModel && model.problem != nil)

        let chose = await model.chooseModel(Drawing.models[0].id)
        XCTAssertTrue(chose)
        try await until { model.setup == .ready && !model.isChoosingModel && !model.showsSetupFunnel }
        XCTAssertTrue(model.setup == .ready && !model.isChoosingModel && !model.showsSetupFunnel)
        XCTAssertEqual(model.supervision.model, Drawing.models[0].name)
    }

    func testMacContextOnboardingStepAndBackNavigation() async throws {
        let (_, macModel) = makeModel {
            $0.session = .signedIn(Drawing.person); $0.setup = .ready; $0.supervision.day = PersonDay(zone: "Europe/Berlin", intro: .going)
            $0.macContext = MacContextState(isSupported: true, hasCompletedOnboardingStep: false, enabledSources: Set(MacContextSource.allCases),
                                            permissions: MacContextPermissions(contacts: .notDetermined, calendar: .granted, reminders: .granted, fullDiskAccess: .denied))
        }
        try await until { macModel.person == Drawing.person && macModel.macContext.isSupported }
        XCTAssertTrue(macModel.needsMacContextSetup && macModel.showsSetupFunnel && !macModel.isInSetupProcess && macModel.setupStepIndex == 3)

        macModel.requestMacContextPermission(.contacts); try await until { macModel.macContext.permissions.contacts == .granted }
        macModel.setMacContextSource(.browsing, enabled: false); try await until { !macModel.macContext.enabledSources.contains(.browsing) }
        macModel.scanMacContextAndContinue(); try await until { macModel.macContext.hasSyncedData }
        XCTAssertTrue(!macModel.macContext.hasCompletedOnboardingStep && macModel.needsMacContextSetup && macModel.setupStepIndex == 3)

        macModel.completeMacContextOnboarding(); try await until { macModel.macContext.hasCompletedOnboardingStep }
        XCTAssertTrue(!macModel.needsMacContextSetup && macModel.isInSetupProcess && macModel.setupStepIndex == 4)

        macModel.clearMacContext(source: nil); try await until { !macModel.macContext.hasSyncedData }
        XCTAssertTrue(macModel.macContext.itemCounts.isEmpty && macModel.macContext.lifeSummary.isEmpty)

        // Back navigation revisits Mac -> Model -> Provider and jumps back cleanly.
        let (_, nav) = makeModel {
            $0.session = .signedIn(Drawing.person); $0.setup = .ready; $0.models = Drawing.models; $0.providers = Drawing.providers
            $0.supervision.model = Drawing.models[0].name; $0.supervision.day = PersonDay(zone: "Europe/Berlin", intro: .going)
            $0.macContext = MacContextState(isSupported: true, hasCompletedOnboardingStep: true, enabledSources: Set(MacContextSource.allCases))
        }
        try await until { nav.isInSetupProcess }
        XCTAssertTrue(nav.setupStepIndex == 4 && nav.canStepBackInSetup)

        nav.stepBackInSetup(); XCTAssertTrue(nav.setupBackStep == .macContext && nav.setupStepIndex == 3 && !nav.isInSetupProcess && nav.showsSetupFunnel && nav.canStepBackInSetup)
        nav.stepBackInSetup(); XCTAssertTrue(nav.setupBackStep == .model && nav.setupStepIndex == 2 && nav.canStepBackInSetup)
        try await until { !nav.models.isEmpty }
        nav.stepBackInSetup(); XCTAssertTrue(nav.setupBackStep == .provider && nav.setupStepIndex == 2 && !nav.canStepBackInSetup)

        nav.returnFromSetupBackStep(); XCTAssertEqual(nav.setupBackStep, .model)
        let choseAlt = await nav.chooseModel(Drawing.models[1].id)
        XCTAssertTrue(choseAlt)
        XCTAssertNil(nav.setupBackStep)
        try await until { nav.supervision.model == Drawing.models[1].name && nav.isInSetupProcess }
        XCTAssertEqual(nav.setupStepIndex, 4)

        nav.jumpToSetupStep(2); XCTAssertTrue(nav.setupBackStep == .model && nav.setupStepIndex == 2)
        nav.returnFromSetupBackStep(); XCTAssertTrue(nav.setupBackStep == nil && nav.isInSetupProcess)
    }
}
#endif
