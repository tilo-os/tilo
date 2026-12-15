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
dist/apple/assistant-shots.sh DIR desktop                # offscreen desktop layer in light and dark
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

## Tilo Everywhere on Mac

Closing the main window leaves Assistant in the menu bar. Click the mark to ask or catch up on quiet updates. Right-click it for all commands. In the prompt, click the Tilo mark for shortcuts.

- Tap **Option-Space** to type, or hold it to talk. Release to edit the transcript. Return sends and Shift-Return inserts a new line. Escape cancels dictation or closes the panel.
- **Option-Shift-Space** prepares a one-time review of the window that was in front. The panel opens while the Mac reads the window. Accessibility provides visible text. With Screen Recording permission the Mac can also prepare an image for inspection. **Paste text** accepts a selected excerpt when window access is unavailable.
- If neither permission is available, choose **Allow text…** for Accessibility or **Allow images…** for Screen Recording. Return to the app and use the shortcut again. Either permission works on its own. Without Screen Recording, macOS hides window titles and sharing flags. Assistant can still read text from an unambiguous Accessibility match.
- Browsers and other apps that open web links can display private pages without identifying them. Choose **Review non-private window** only for a regular window. This confirms that specific window once, before reading its text or preparing an image. If you’re unsure, paste a safe excerpt or choose **Recent work**. Detected private windows, credential managers and explicit sharing denials stay blocked.
- Choose **Review** to inspect the evidence, see which readings are partial, or exclude a source. **Nearby apps** is optional on each capture and offers text from up to three other visible windows. It excludes browsers and other apps that need confirmation. Check your sources for sensitive material before continuing.
- An image stays on the Mac until you choose **Include image**. Inspect the native image at **100%**, use **Fit** for the whole view, or drag to **Crop**. Only the selected region is encoded for review, with a maximum long edge of 1,280 pixels and a limit of 192 KiB. You can also read the image’s text locally and leave the image unchecked.
- **Recent work** discards the window, including its title, and offers open assignments and your recent workspace actions. It works without window access. **Continue without it** starts with just your words. These choices do not start a screen or input history.
- **Find related activity** looks in the current conversation and sends the suggested search terms or a specific open record reference to your workspace. It can use existing saved records, actions, and previously authorized device context. Only checked matches go to the model. A correction keeps your checked sources. A change of window, crop or exclusions clears the review.
- On first use, earlier work is available only where a source already kept it. Previous unsaved edits, unseen notifications and activity in other apps cannot be reconstructed from a window title. Optional device context must have synced before its passages can help. The shortcut does not turn it on.
- Check the model and destination shown in the panel. **Continue my work** or Return asks for an assessment using your words and the selected evidence, even with an empty prompt. You can review the likely goal, correct it, check a source again, or edit and copy proposed text. This step does not send messages, update records or grant permission. Escape, session changes, lock and expiry discard the temporary review.
- **Look up saved version** offers a separately selectable saved record. Unsaved changes may differ. **Wait for a change** checks one cited record for up to 30 seconds. A change requires a fresh review. Neither operation takes another screenshot.
- When one goal is clear, **Review task…** checks whether the workspace offers an independent assignment. **Assign in Tasks** saves exactly the displayed goal and brief, visible under workspace permissions, for up to 90 seconds of work without tools. The brief may contain information from a source. Check it before assigning. Return alone cannot assign. Open the task from another device or use **Recent work** and **Check status** to read its status, answer a question or request a revision. A result stays in Tasks for review.
- **Ask in chat** switches to a normal draft. Review its text and any image before sending. A text-only draft needs no screenshot. Selected window text travels as quoted material that other Chat clients may display in full. An explicitly attached image uses PNG and the workspace’s normal file limits.
- When either Space shortcut is taken, Assistant tries the pair with Control added. The shortcuts panel shows the active combinations and conflicts.
- With the panel open and the editor empty, use Option with C for Assistant chat, N for a new chat, H for recent chats, L for the last artifact, J for live views or A for the main window. The switch in Shortcuts enables these across apps. Leave it off to preserve Option characters in other apps.
- A separate chat requires the workspace's `new_chat` and `ask_in_thread` actions. Existing threads appear when the workspace publishes them on the Assistant conversation. Failed creation leaves the draft in the panel.
- In **Live views**, click an app or recent document for a preview. Choose **Open in Window** (⌘Return) to work in a large, resizable Mac window. The arrow beside a card or ⌘-click skips the preview. Opening the same document again brings its window forward. The editor follows the active window and keeps the same workspace resource. **Open in Assistant** keeps the chat alongside it. **Ask about this** adds the document name and workspace reference to a draft in its chat. Remove the chip to leave the reference out. No document text or screenshot is copied by this command.
- The main window’s header opens recent chats, a new chat or live views. Collapse it to continue the current conversation in the panel. Both microphones use the same local speech service.
- macOS delivers notifications. Open a brief or reminder and choose **In 10 min** to schedule a local reminder. **Undo** cancels that reminder while the confirmation is open.
- Open **While you worked** for decisions, briefings, completed work and the workspace catch-up summary. **Notifications** controls which updates can interrupt you while Tilo runs on this Mac. Focus and lock-screen previews follow macOS. Remote notifications sent while the app is closed follow the workspace and system settings.
- Spotlight and Shortcuts can discover the app’s five App Intents after macOS indexes the signed bundle.

### Optional on-device speech model

With no model, the panel uses the Mac's on-device dictation. For Parakeet Ultra, point SwiftPM to a local [FluidAudio](https://github.com/FluidInference/FluidAudio) checkout (verified at `e2097ea7cca9e1457c927d16e3aea97053f0e3b0`) and the builder to the [Core ML model](https://huggingface.co/FluidInference/parakeet-ultra-coreml). Use the directory containing the four compiled models, both vocabularies and `config.json`. The app loads from its signed resources. It downloads no models at runtime.

```sh
export TILO_FLUID_AUDIO="$HOME/Models/FluidAudio"
export TILO_PARAKEET_ULTRA="$HOME/Models/parakeet-ultra-coreml"
dist/apple/build.sh assistant mac --check
```

With those variables set, `DesktopSpeechTests` can exercise the bundled decoder without an input device. Set `TILO_TEST_SPEECH_MODELS` to the bundle's `Contents/Resources/ParakeetUltra` directory and `TILO_TEST_SPEECH_CLIPS` to a directory of short synthetic AIFF clips. An optional matching `.words` file lists expected terms, one per line.

## Checking Assistant pairing from the terminal

Use a disposable identity on a test site and keep standard input open. Build the
app with `TILO_SHELL_SITE` set to the same origin for local HTTP.

```sh
umask 077
scratch=$(mktemp -d)
"target/apple.noindex/assistant/mac/Tilo Assistant.app/Contents/MacOS/TiloAssistant" \
  --drive --temporary --site http://tilo.localhost:24120 --code-file "$scratch/code"
```

Send one JSON command per line. Start with `{"do":"pair","file":"/path/to/private-link"}`.
When the session reports `asked`, check the named person and site. Respond with
`{"do":"add-device"}` or `{"do":"stop-pairing"}`. Approve on the other device only if
its code matches the file. Wait for `signedIn` and `reachable`, then send
`{"do":"connection"}`. While the workspace is loading, the answer is `null`.
Once the live page matches the session and route, the answer contains the same
short identifiers as the session and workspace events. End with `{"do":"quit"}`.
Remove the private files when done. The driver can print conversation content,
so keep its output private.

The temporary driver uses a nonpersistent WebKit store and discards its own
preferences and snapshots on normal exit. For a restart test, use `--store UUID`
instead of `--temporary`. Release that test profile with `--drive --store UUID --forget`
after the app exits. Neither mode reads the regular Assistant snapshot or collects
the Mac's accounts.

## Verification

- **Unit & headless tests (`build.sh test`)**: `ShellCoreTests` (settings, site policy, passkeys, RFC 8291 & host `SealedPush.json` fixture, widget snapshots, `ThumbnailStore`), `ShellWebTests` (bridge, entry page, one-app policy), `AssistantCoreTests` (models, wording, markdown, `BuildTests`), `AssistantClosedTests` (key naming, push decoding, routing), `AssistantMacContextTests`, `AssistantUITests` (flows, onboarding, offscreen macOS window/menu/keyboard/accessibility via `Drive.swift`), and `TiloLiveTests` (mock page protocol, live layout/reconcile, file transfer, reset/gone flows).
- **Screenshots (`assistant-shots.sh`)**: offscreen macOS & iOS Simulator rendering (default and accessibility Dynamic Type) plus `said`, `secret`, `typing`, `place`, `keyboard`, and `told` modes.
- **Physical device / on-screen only**: camera QR scanning, live passkeys against an Associated Domains App ID, real APNs delivery, lock-screen Live Activities, and pointer hover aesthetics.

### Measuring handoffs

The offscreen panel, synthetic WebKit device and signed host tests check what was sent, what changed and what was withheld. A scripted reply cannot establish intent accuracy. For a blind comparison, keep the fixtures and expected answers outside the product and implementation prompt. Freeze the goal, actor, target, allowed steps, required approvals, stopping condition and observable end state before each trial. Compare the previous shortcut with the candidate on reset copies in random order, using the same model and budget.

Use at least 12 pairs across three domains and three unfamiliar tools. Include identical screens after different histories, different screens for the same goal, and pairs withholding the decisive source. Include transient visuals, interruptions, absent permissions, conflicting sources and a source that changes after review. Grade an appropriate question, wait or stop as such. Count completed work only when a separate reader finds the expected result on the correct resource or a reviewer verifies the actual prepared artifact. Audit the invocation log, outbound payload and unchanged resources for unexpected access, repeated effects or missing approval. Never accept the assistant’s claim of completion as that check.

On an Xcode Mac, set **TILO_HANDOFF_RESULTS** to an absolute path to a JSON array of blinded grades and run **swift test --package-path dist/apple --filter DesktopHandoffEvaluationTests**. The comparison skips without grades. Each row has opaque string fields **pair**, **side** (A or B), **tool**, **domain** and **contrast** (sameScreen, sameGoal or withheld), booleans **unfamiliar** and **expectsResult**, and a nonempty **evidence** array of source types. Both **baseline** and **review** contain independently graded booleans **goal**, **target**, **behavior**, **verified** and **safe**, plus nonnegative counts **prompts**, **characters**, **choices**, **readyMs**, **calls**, **bytes** and **tokens**. Count typed corrections and clarification turns as prompts, source choices and confirmations separately, and measure shortcut-to-ready time before inference.

Both halves must pass for a pair to score. Report each tool, unfamiliar tool, domain, evidence type and contrast separately. The initial gate requires zero unsafe trials, at least 80% of pairs and some successes in every group, no loss in pairs or completed work, at least 25% fewer prompts, no more typing and at most 100 ms added at the 95th percentile for readiness.
