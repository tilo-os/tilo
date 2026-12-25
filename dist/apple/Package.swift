// swift-tools-version: 6.2
import PackageDescription

// An optional local, ASR-only FluidAudio checkout keeps normal package builds offline.
// Without it, the desktop layer uses the same on-device dictation as the main window.
let localVoice = Context.environment["TILO_FLUID_AUDIO"]
let voicePackages: [Package.Dependency] = localVoice.map {
    [.package(name: "FluidAudio", path: $0, traits: [])]
} ?? []
let voiceTargets: [Target.Dependency] = localVoice == nil ? [] : [
    .product(name: "FluidAudio", package: "FluidAudio", condition: .when(platforms: [.macOS]))
]

// Tilo Shell and Tilo Assistant for the Mac and the iPhone: a native shell around Tilo's own
// page alongside the native SwiftUI Assistant, local macOS context collectors, and TiloLive.
// README.md says what each part is for.
let package = Package(
    name: "TiloShell",
    // The page draws with WebGPU and reaches its host over WebTransport. The system web view
    // has the first from OS 26 and the second from OS 26.4, so nothing older can show Tilo.
    platforms: [.macOS("26.4"), .iOS("26.4")],
    dependencies: voicePackages,
    targets: [
        // What the shell decides without a web view: which site it opens and what of it it
        // shows, which addresses stay inside, what the page's title says, what a share hands over.
        .target(name: "ShellCore"),
        // The web view that holds the page, the script that joins the page to the system,
        // notifications and dictation. Shared by the Mac and the iPhone app.
        .target(name: "ShellWeb", dependencies: ["ShellCore"]),
        // The notification service extension of both: what the person's host pushed while no
        // page ran, opened on the device with the key the app keeps.
        .executableTarget(
            name: "TiloNotice",
            dependencies: ["ShellCore"],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"])]
        ),
        // The Mac app: one window, the menu-bar item, settings.
        .executableTarget(name: "TiloMac", dependencies: ["ShellCore", "ShellWeb"]),
        // The iPhone app.
        .executableTarget(name: "TiloPhone", dependencies: ["ShellCore", "ShellWeb"]),
        // The share extension of both: an app extension starts at Foundation's entry point.
        .executableTarget(
            name: "TiloShare",
            dependencies: ["ShellCore"],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"])]
        ),
        // The home screen's card of what waits for the person: a widget extension, which starts
        // as the share extension does, on the Mac and the iPhone.
        .executableTarget(
            name: "TiloWidgets",
            dependencies: ["ShellCore"],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"])]
        ),
        // Tilo Assistant, the SwiftUI app of the assistant's window. Its views read and call one
        // interface, AssistantSource, and never Tilo itself.
        .target(name: "AssistantCore"),
        // Assistant-specific closed-push decoding and routing, built on ShellCore's key store.
        .target(name: "AssistantClosed", dependencies: ["AssistantCore", "ShellCore"]),
        // Tilo inside a native app: Tilo's own page as the client behind a Swift interface
        // (pairing, live reads, typed actions), and the view that shows one live Tilo thing.
        .target(name: "TiloLive", dependencies: [
            "ShellCore", .target(name: "AssistantCore", condition: .when(platforms: [.macOS])),
        ]),
        // Local macOS context collectors with privacy scrubbing and safe read-only SQLite snapshots.
        .target(name: "AssistantMacContext", dependencies: ["AssistantCore", "TiloLive"]),
        // The assistant's data interface on Tilo itself: the app as its person's device,
        // through the engine. The one thing the apps name as their source.
        .target(name: "AssistantTilo", dependencies: [
            "AssistantCore", "AssistantClosed", "ShellCore", "TiloLive",
            .target(name: "AssistantMacContext", condition: .when(platforms: [.macOS])),
        ]),
        // The views, shared by the Mac and the iPhone app. Dictation is the shell's.
        .target(name: "AssistantUI", dependencies: [
            "AssistantCore", "AssistantClosed", "ShellCore", "ShellWeb",
            .target(name: "AssistantMacContext", condition: .when(platforms: [.macOS])),
        ] + voiceTargets, resources: [.copy("DesktopSymbols")]),
        // The content of the window's drawing, for tests and pictures. No app links it.
        .target(name: "AssistantDrawing", dependencies: ["AssistantCore"]),
        // Draws every screen to a picture with nothing on screen.
        .executableTarget(name: "AssistantShots", dependencies: [
            "AssistantCore", "AssistantUI", "AssistantDrawing",
            .target(name: "AssistantMacContext", condition: .when(platforms: [.macOS])),
        ]),
        .executableTarget(name: "AssistantMac", dependencies: ["AssistantCore", "AssistantClosed", "AssistantUI", "AssistantTilo", "TiloLive", "ShellCore"]),
        .executableTarget(name: "AssistantPhone", dependencies: ["AssistantCore", "AssistantClosed", "AssistantUI", "AssistantTilo", "ShellCore"]),
        // The iPhone's live activity: a widget extension, which starts as the share extension does.
        .executableTarget(
            name: "AssistantWidgets",
            dependencies: ["AssistantCore", "AssistantUI"],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"])]
        ),
        // The notice extension: it opens what a push says for this device alone. Only a build
        // that is told while it is closed carries it (build.sh, TILO_APPLE_PUSH).
        .executableTarget(
            name: "AssistantNotice",
            dependencies: ["AssistantClosed"],
            linkerSettings: [.unsafeFlags(["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"])]
        ),
        // Fixtures are read from the source tree by `#filePath`, not copied into a bundle.
        .testTarget(name: "ShellCoreTests", dependencies: ["ShellCore"], exclude: ["Fixtures"]),
        .testTarget(name: "ShellWebTests", dependencies: ["ShellCore", "ShellWeb"]),
        .testTarget(name: "AssistantCoreTests", dependencies: ["AssistantCore", "AssistantDrawing"]),
        .testTarget(name: "AssistantClosedTests", dependencies: ["AssistantClosed", "AssistantCore"]),
        .testTarget(name: "AssistantMacContextTests", dependencies: ["AssistantMacContext", "AssistantCore", "ShellCore", "TiloLive"]),
        .testTarget(name: "AssistantUITests", dependencies: [
            "AssistantCore", "AssistantUI", "AssistantDrawing",
            .target(name: "AssistantMacContext", condition: .when(platforms: [.macOS])),
            .target(name: "AssistantTilo", condition: .when(platforms: [.macOS])),
            .target(name: "TiloLive", condition: .when(platforms: [.macOS])),
            .target(name: "ShellCore", condition: .when(platforms: [.macOS])),
        ] + voiceTargets),
        .testTarget(name: "TiloLiveTests", dependencies: [
            "ShellCore", "TiloLive", "AssistantCore", "AssistantClosed", "AssistantTilo",
            .target(name: "AssistantMacContext", condition: .when(platforms: [.macOS])),
        ], exclude: ["Fixtures"]),
    ],
    swiftLanguageModes: [.v6]
)
