# Tilo for Mac and iPhone

Two native Apple apps share one Swift package (macOS 26.4+ / iOS 26.4+, required for WebGPU + WebTransport in `WKWebView`):

- **Tilo Shell** (`so.tilo.assistant.shell`): native shell around Tilo's full web desktop with persistent site data, entry-page pairing/scanning, system notifications, menu-bar status, on-device dictation, share extension, home-screen widgets / Live Activities, passkeys, and end-to-end encrypted APNs push while closed. Shell sources and `Bundle/` never name a specific app.
- **Tilo Assistant** (`so.tilo.assistant`): native SwiftUI Assistant app backed by a hidden `WKWebView` engine (`TiloLive` / `AssistantTilo`), embedding live Tilo views inline and in Split Studio panes, local macOS context collection (`AssistantMacContext`), iOS Live Activities, and end-to-end encrypted APNs push.

## Package Layout

```text
Package.swift                targets and OS 26.4+ platform floor
Sources/ShellCore            site policy, settings, share handoff, JS bridge, closed push keys, widget snapshots, ThumbnailStore
Sources/ShellWeb             WKWebView host, notifications, on-device dictation, diagnostics check
Sources/TiloMac              Tilo Shell macOS app (window, menu bar, settings)
Sources/TiloPhone            Tilo Shell iOS app
Sources/TiloShare            Tilo Shell share extension (macOS & iOS)
Sources/TiloNotice           Tilo Shell APNs notification service extension
Sources/TiloWidgets          Tilo Shell home-screen widget & iOS Live Activity extension
Sources/TiloLive             hidden WKWebView engine, typed read/invoke/changes, LiveStage, multi-pane views
Sources/AssistantCore        domain models, AssistantSource interface, Markdown, notices, wording
Sources/AssistantClosed      assistant push decoding & notification routing (reuses ShellCore's key store)
Sources/AssistantMacContext  local macOS collectors with privacy scrubbing & read-only SQLite snapshots
Sources/AssistantTilo        AssistantSource backed by TiloEngine (conversations, tasks, told, files, context sync)
Sources/AssistantUI          shared SwiftUI macOS/iOS views, composer, Split Studio, onboarding, notifications
Sources/AssistantDrawing     fixture scenarios for tests and headless screenshots (not linked by apps)
Sources/AssistantShots       offscreen screenshot renderer
Sources/AssistantMac         Tilo Assistant macOS entry point
Sources/AssistantPhone       Tilo Assistant iOS entry point
Sources/AssistantWidgets     Tilo Assistant iOS Live Activity widget extension
Sources/AssistantNotice      Tilo Assistant APNs notification service extension
Bundle/                      Tilo Shell Info.plists, entitlements, localization, Settings.bundle, AppIcon.svg
AssistantBundle/             Tilo Assistant Info.plists, entitlements, localization, AppIcon.svg
build.sh                     builds, signs, checks, and installs both shell and assistant
assistant-shots.sh           offscreen light/dark macOS & iOS Simulator screenshots
```

## Build, Check, Run

`build.sh` takes `shell` (default) or `assistant` first; bundles land in `target/apple.noindex/<app>/` (excluded from Spotlight).

```sh
dist/apple/build.sh test                                 # headless package tests (all 7 suites)
dist/apple/build.sh shell mac --check --live             # build, sign, and check Tilo Shell on Mac
dist/apple/build.sh shell simulator --live               # Tilo Shell iOS simulator check
dist/apple/build.sh shell iphone --install               # install Tilo Shell on connected iPhone
dist/apple/build.sh assistant mac --check                # build, sign, and check Tilo Assistant on Mac
dist/apple/build.sh assistant iphone --install           # install Tilo Assistant + widget extension on iPhone
TILO_APPLE_PUSH=1 dist/apple/build.sh assistant iphone   # include APNs push + AssistantNotice extension
dist/apple/assistant-shots.sh DIR                        # offscreen light/dark Mac + iOS screenshots
dist/apple/assistant-shots.sh DIR roster                 # native Roster demo, light/dark renders and layout checks
open "DIR/Roster Demo.app"                               # ⌘1 main chat, ⌘2 board update, ⌘3 usage investigation
open "target/apple.noindex/shell/mac/Tilo Shell.app"
```

Key environment variables (full list at the top of `build.sh`):
- `TILO_APPLE_SIGNING_IDENTITY`, `TILO_APPLE_PROFILE`, `TILO_APPLE_MAC_PROFILE`, `TILO_APPLE_SHARE_PROFILE`, `TILO_APPLE_WIDGETS_PROFILE`, `TILO_APPLE_NOTICE_PROFILE`: code signing and provisioning profiles.
- `TILO_SHELL_SITE` (default `https://tilo.sh`), `TILO_SHELL_APP`: default origin and initial app.
- `TILO_VERSION` (default `dist/VERSION`): release version; build number comes from git commit count (`TiloCommit` records commit SHA).
- `TILO_APPLE_PUSH=1`: enables APNs entitlements and the notice service extension when granted by the provisioning profile.
- `TILO_APPLE_PASSKEY_SITES`: hosts for `webcredentials:` Associated Domains (`?mode=developer` supported on dev builds; site serves `/.well-known/apple-app-site-association` via `TILO_WEB_APPLE_APPS`).

On a real iPhone, run headless checks via:
```sh
xcrun devicectl device process launch --console --device <id> so.tilo.assistant.shell --check --quit
```

## Verification

- **Unit & headless tests (`build.sh test`)**: `ShellCoreTests` (settings, site policy, passkeys, RFC 8291 & host `SealedPush.json` fixture, widget snapshots, `ThumbnailStore`), `ShellWebTests` (bridge, entry page, one-app policy), `AssistantCoreTests` (models, wording, markdown, `BuildTests`), `AssistantClosedTests` (key naming, push decoding, routing), `AssistantMacContextTests`, `AssistantUITests` (flows, onboarding, offscreen macOS window/menu/keyboard/accessibility via `Drive.swift`), and `TiloLiveTests` (mock page protocol, live layout/reconcile, file transfer, reset/gone flows).
- **Screenshots (`assistant-shots.sh`)**: offscreen macOS & iOS Simulator rendering (default and accessibility Dynamic Type) plus `said`, `secret`, `typing`, `place`, `keyboard`, and `told` modes.
- **Physical device / on-screen only**: camera QR scanning, live passkeys against an Associated Domains App ID, real APNs delivery, lock-screen Live Activities, and pointer hover aesthetics.
