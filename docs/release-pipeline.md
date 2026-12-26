# Release pipeline

Tilo releases these component families independently. A release tag for one family
does not fan out into unrelated builds:

| Component | Publication trigger | Expensive work | Published output |
|---|---|---|---|
| Server, Lounge, web entry, `tilo` and `tilolang` commands | A `vX.Y.Z` tag (t's `tag:vX.Y.Z` checks), or a dispatch of one of them on that tag | The frozen RPM set of each architecture that has a build node, the images, the musl builds of both commands | Images under `sha-<commit>`, the version and `latest`; the CLI archives (`tilo-<os>-<arch>.tar.gz` and `tilolang-<os>-<arch>.tar.gz` under one signed SHA256SUMS); the published `set-<fingerprint>-<arch>` RPM snapshots |
| Apps | A dispatch of t's app release checks (`apps-build-{arch}`, `sign-apps-{arch}`, `app-reproducible-{arch}`, `app-release-smoke-{arch}`) | Both native architectures: the compile, the signed package, and the render/engine smoke | Signed, reproducible tapps built on t; `publish-apps-{arch}`, dispatched on main, puts them, the Tilo and tilolang runtimes and the language packs in the registry at apps.tilo.so |
| Desktop session | A dispatch of `desktop-package-{arch}`; `publish-desktop-payload` publishes the OS payload | Both native architectures' host-package jobs, run serially per architecture | Install-tested Debian, RPM, Arch and Nix packages; the immutable OS payload under `publish-desktop-payload` |
| OS | `publish-os-release` dispatched on a protected `vos-<date>.<attempt>` or `vX.Y.Z` tag | Release image, sealed-image boot, boot signing, independent rebuild | Signed generation image, SBOM, provenance and freshness |
| Server OS | A dispatch on a `vX.Y.Z` tag (t's `publish-host`) | The server's programs, the package-snapshot base, the sealed image booted in a VM under Secure Boot | The signed server image, its UKI signed for Secure Boot, in `registry.tilo.so/tilo/tilo-host` under `sha-<commit>`, `gen<N>`, `<version>` and `latest` |
| Tilo Installer | Relevant protected `main` pushes build the native packages; `imager-vX.Y.Z` for releases, with t's installer media checks dispatched on the published OS release | Six native host-package jobs; `medium/disk-{arch}` builds the live disk, `medium/imager-{arch}` packages it and its internal bundle while `medium/cycle-{arch}` proves the graphical install, `release/internal-cycle-{arch}` the USB-free round trip with each packaged Linux installer, `medium/whpx-aarch64` and `target-policy/imager-{arch}` the Windows on ARM medium and the TPM boot bundle | Signed Linux/Windows and signed/notarized macOS downloads; immutable source-revision prereleases on main |
| Python and TypeScript SDKs | A `vX.Y.Z` tag (t's `publish-sdks`, `on = ["tag:v…"]`) | The two packages built and read back, and their suites, which the publish needs | `tilo-sdk` on PyPI and `tilo-sdk` on npm, at the tag's version; re-running the tag's step skips what is already published |
| Builder crates | A `vX.Y.Z` tag (t's `publish-crates`) | Every ready crate packaged, size-checked and built from its package alone (`publish-crates-dry-run`, which the publish needs) | The toolkit, the app SDK and tilolang (`tilo-ui`, `tilo-app`, `tilolang`, `tilolang-runtime`, `tilolang-lex`, `tilolang-cli`, `tilolang-web`) and every crate they build on, forks included, on crates.io at the tag's version; re-running skips what is already published |
| tilolang on npm | A `vX.Y.Z` tag (t's `publish-npm-tilolang`) | tilolang-web's browser build (`tilolang-npm`), packed and read back | `tilolang` on npm at the tag's version: the page module, its WebAssembly and its startup fonts |

The SDKs, the builder crates and the npm `tilolang` carry no version in the tree: the tag's is
written into a copy of each manifest at publish time, and `main` builds the same packages with a
stand-in version (0.0.0) and no credentials. Their native halves (platform wheels of `tilo-sdk`, and
the `tilo-sdk-native` packages) are designed in
[Publishing the SDKs](publishing.md#native-packages) and publish as a step beside this one when
those crates land. The registry tokens (`NPM_TOKEN`, `PYPI_TOKEN`, `CARGO_REGISTRY_TOKEN`) are
stored secrets, not identity tokens: neither PyPI, npm's provenance nor crates.io's trusted
publishing accepts Forgejo's or t's identity.

The builder crates are a computed set, never a list: `tools/sdk/publish_check.py` takes the
closure of its roots, and each crate in it is *ready* (marked `publish = true`, nothing in its
way, everything it builds on ready), *waiting* (marked, but built on a patched crate whose fork
is not published yet, or on a crate that is not ready), *pending* (`publish = false`) or
*blocked* (marked, but its own manifest is not publishable: a missing description, a path
dependency without a version). The dry run on `main` fails on a blocked crate, on a name
crates.io holds for another project, on a package over crates.io's 10 MiB and on a package that
does not build from its own files; waiting and pending crates are reported and wait. Every ready
crate is published at the tag's version, and every dependency between them asks for exactly that
version, so a project that uses two of them always gets one release of both. crates.io limits
how fast new names are taken, so the first release of many crates stops partway; dispatching
`publish-crates` on the tag again carries on from where it stopped.

The `tilolang` command is built with `tilo` (`cli-{arch}`, `cli-macos-cross-{arch}`), summed and
signed with it, and published beside it in the same release directory, so
`https://tilo.sh/releases/<version>/` holds both. `dist/install/tilolang.sh`, served at
`https://tilolang.dev/install`, installs it from there; it is `dist/install/tilo.sh` with its
own values, written by `dist/install/installers.py`, so both installers check the same sums and
signature the same way.

Continuous app packaging is a dispatch of t's app release checks: `apps-build-{arch}`
compiles the default collection, `sign-apps-{arch}` signs it, `app-reproducible-{arch}`
proves two builds of an app match, and `app-release-smoke-{arch}` proves every app
draws and loads its engine. `publish-apps-{arch}` (`tools/apps/publish-apps.sh`), dispatched
on main with `--publish`, submits what `sign-apps-{arch}` signed to the registry at
apps.tilo.so: it refuses a catalogue at another package format and a release whose keys are not
the ones devices already trust (the registry's allowlisted publisher, and
`os/registry-runtime-publisher.hex` for the runtimes). The packaging coordinator that would have
dispatched qualification runs was never enabled and is gone. OS releases happen only when
someone runs one on a release tag; never per push.

Kernel and kernel buildroot snapshots remain input-promotion work: they run only
when their pinned input set changes, and an OS release consumes their immutable
digests. The RPM snapshot is not: a release tag builds, signs and publishes the
package set its own tree resolves (t's `publish-rpms`), and the images of that tag
install from the published set, so nothing signs an image built from a set that is
not published. Main builds and tests the set and publishes nothing.

Each architecture's set is published on its own, so a release tag with only one
architecture's node connected publishes that architecture: its images install from the
set it published, and the other architecture's set is published by a dispatch on a node
of it. An image never installs from another architecture's set, and never signs one that
is not published.

## Cutting and stabilizing a release (`main` → `stable`)

`main` is the unstable integration branch: commits land continuously and only fast, affected checks
run on every push. Releases are never cut directly from an unverified `main` head; they go through
the `stable` branch:

1. **Pick a candidate from `main`**: run `t main --repo tilo` and `t stable --repo tilo` to see
   how far `stable` lags `main` and which recent commits have the cleanest verdict. Exclude known-bad
   commits with `t stable exclude <commit> --reason "..."` when needed.
2. **Verify the candidate before moving `stable`**: run `t stable verify <commit>` to run the
   candidate's missing checks (including the `on = ["idle", "stable"]` release-grade suites) without
   blocking `main`.
3. **Cut or advance `stable` and stabilize**: branch or merge the candidate onto `stable`. Every
   push to `stable` runs all `on = ["stable"]` checks in `t.toml` (`t` never moves `stable`
   automatically). Fix release blockers directly on `stable` until every required check is green.
4. **Tag and publish from `stable`**: tag `vX.Y.Z` on the green `stable` commit (or dispatch
   component releases with `t dispatch <check> --ref stable ... --publish`).
5. **Port stabilization fixes back to `main`**: cherry-pick or merge every fix made on `stable`
   back onto `main` so the next release does not regress.

Note: `t stable --repo tilo` requires `stable = "stable"` under `[[repo]] name = "tilo"` in
`tilo/infra` (`clusters/prod/apps/t-staging-aws/config.sops.yaml`).

## Fast validation versus release checks

For first-login changes, pick the smallest check that exercises the change.

| What changed | What to run |
| --- | --- |
| How the installer reads setup files from media | `t test suite-os --test os/tests/setup_handoff_transport.sh` |
| Sign-in, one-time codes or resuming setup after a restart | `t test setup-startup` |
| Adding another computer with a ticket and opening its workspaces | `t test device-login/tilo-runtime` |
| Opening apps from the desktop during setup | `t test setup-walk/tilo-session` |

The startup check runs the session and onboarding library tests with temporary
identities. The device login check runs the device service in process and
uses the test binary as the client for first app launch. The desktop walk
builds the launcher and app host. To verify boot from a particular disk,
use the hardware profile and record the result on the device.

Pull requests use the cheapest job that proves the affected boundary:

- Rust tests use the affected-package graph in **Check affected workspace packages**.
- The app release checks (`apps-build-{arch}` and its dependents) are dispatches,
  not part of an ordinary change's run.
- Desktop changes run the preflight contracts. Full distribution builds happen
  when `desktop-package-{arch}` is dispatched; the job builds cold, because a
  payload that can be published never compiles through a shared cache. The Arch
  and Nix packages also build on their own, in `package/arch` and `package/nix`:
  one userspace each, install-tested and kept with their checksums.
- Full OS builds (`tools/ci/publish/os-image.sh`) do not run on ordinary
  `main` pushes. Every OS image carries the Browser's Chromium engine
  runtime, built from the pinned CEF distribution in the image build.
- Installer changes retain affected-package checks. Relevant protected `main`
  pushes also publish signed native Installer prereleases on all six existing
  platform/architecture jobs, subject to the exact-source qualification checks.
  Main reuses reviewed, signed published media; it does not build media or OS
  images. Stable tags retain distribution and website promotion. Manual runs
  default to Linux x86_64; tags, automatic main publication or `full_native`
  enable both architectures on Linux, Windows and macOS. See
  [Installer release operations](imager-release-operations.md#automatic-main-downloads)
  for required catalogs, native hosts and narrowly scoped broker authorization.
  The Forgejo repository/branch API supplies workflow protection preflight;
  it cannot replace the signing broker's authenticated protected-ref claims.

t keys every check by what it reads and serves a result across commits that keep
its inputs, so the app release needs no artifact hand-off between jobs:
`sign-apps-{arch}` reads `apps-build-{arch}`'s tree, and
`app-release-smoke-{arch}` reads the signed release it wrote. A collection build packages the whole
default collection; t compiles only what changed. OS images and desktop
distributions can pin a published collection by version and architecture
without compiling apps again.

Both native architectures run on t: `desktop-package-amd64` and
`desktop-package-arm64` build and install-test every distribution userspace when
dispatched. This is not a support claim:
[the install contract](install-contract.json) still marks ARM64 desktop sessions
as planned, and architecture-specific install/release receipts and the product
owner's support-matrix decision remain separate from building them.

The Fedora desktop job also emits a small deterministic OS payload containing
the same install-tested `tilo-session`, `tilo-launcher`, `tilo-runtime`
and `tilo-unlock-helper` binaries. `publish-desktop-payload` publishes it
immutably and advances `TILO_DESKTOP_PAYLOAD_{URL,SHA256}_{X86_64,AARCH64}`.
Trusted OS composition downloads the matching architecture and omits those four
Cargo packages from its build. OS-only changes therefore test the desktop/OS integration without
recompiling the desktop. Scheduled/manual OS builds exercise this immutable
integration boundary; ordinary PRs do not run the OS image check. The OS
build reuses the payload only while it is current: the payload's
`manifest.json` records its source revision, and if any Rust or Cargo input
(`Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.cargo`, `crates`, `apps`,
`vendor`) changed between that revision and the build commit, or the revision
cannot be fetched, the OS build compiles the desktop from its own source
instead of shipping an older compositor.

Each architecture collection also contains the signed `tilo-runtime` bundle
built in the same Cargo graph as its thin app binaries. The OS verifies and
installs that exact runtime; it never independently relinks
`libruntime_dylib.so`, whose Rust symbol hashes would otherwise make reused
tapps ABI-incompatible.

Set repository variables `TILO_APP_COLLECTION_URL` and
`TILO_APP_COLLECTION_SHA256`, and `TILO_APP_COLLECTION_PUBLISHER` to make that
pinned bundle the normal OS input.
The outer SHA-256 is checked before extraction, every tapp/index checksum is
checked again, every tapp must carry the expected publisher identity, and
tagged OS provenance records the collection digest. Leaving the variables empty
preserves the source-build fallback for bootstrap work.
A publication advances the URL and digest variables. Architecture-specific
`TILO_APP_COLLECTION_{URL,SHA256}_{X86_64,AARCH64}` variables are maintained as
both native jobs publish; the unsuffixed pair remains the x86_64
compatibility channel.

An app publication requires `TILO_PACKAGE_PUBLIC_BASE_URL`, set to the public
HTTPS generic-package base (currently
`https://code.tilo.so/api/packages/tilo/generic`). Registry traffic may use
the runner's internal endpoint, but receipts and persisted collection-channel
URLs always derive from this public base.

The signed registry entry is product-complete: `dist/apps/registry-metadata.toml`
defines each downloadable app's English name fallback, description, and card
tagline. `tools/apps/registry_metadata.py` detects shipped UI languages and
creates an owned icon for every app; checked-in screenshots are included when
available. The release uploads that immutable artwork under `apps.tilo.so`
before it submits the entry, so clients never receive a blank image set.

## App selection and collections

Collections live in `dist/apps/app-collections.toml`, and each names its apps: a
tilolang package under `apps/tl` as `tl-<name>`, a native app under `apps/` by its
directory. A package joins in the change that retires any native app it replaces,
so a release never ships two apps for one thing. Small scenario-specific sets can
extend another collection and exclude entries, or list apps directly.

`image` is the set an OS image bakes into its read-only store: the `default`
collection, so every native app and the tilolang packages in place of those they
replaced. Each named package is compiled and signed by `tilolang build` and
installed through the same `app` a native tapp goes through; it runs on
the tilolang runtime bundle (one signed `tilolang/<version>` bundle directory),
which the image bakes into `/usr/lib/tilo-runtime` beside the Tilo runtime.

The Browser is an ordinary member of the fleet. Its engine is not: the
Chromium engine runtime is a signed runtime bundle the OS image builds from the
pinned CEF distribution and installs at `/usr/lib/tilo-runtime/<version>`, and
the Browser's manifest names it under `[package].optional-runtimes`.

Examples:

```sh
# Validate the recovery set locally.
python3 tools/apps/app_release.py --collection recovery

# Package two apps in one Cargo invocation.
TILO_RELEASE_APPS='notes calculator' dist/apps/package-apps.sh
```

A dispatch of the app release checks builds the full default collection; t
compiles only what changed. Signing uses the configured `TAPP_PUBLISHER_IDENTITY`
secret. Manual imager runs with `full_native` rehearse the enabled Linux, Windows
and macOS matrix without publication; only the imager option allocates macOS
hosts.

App collection or desktop payload publication does not release an OS version.

## How a source change reaches a disk

Tilo builds the OS natively on Linux workers. The x86-64 worker and the ARM64
worker follow the same [layer definitions](../os/image/layers.toml). Each
resolves the [pinned Fedora bootc base](../os/base-snapshot.env) for its CPU
and uses a frozen repository of RPMs for that architecture. A generic release
has two bootable OCI images. One signed index identifies both by digest.

```text
For each of x86_64 and aarch64

  base + frozen RPMs
    ├── packages → kernel → system → trust ──────────────────────┐
    └── builder ┬── early-boot greeter ─────────────────────────┤
                └── compile ┬── apps and runtimes → payload ────┤
                            ├── system components ──────────────┤
                            │                               image layer
                            │                                   │
                            └── desktop programs ──────────→ compose
                                                                │
                                                        bootable OCI image
```

[The compiler](../os/image/compile.sh) runs separately from image assembly.
The builder provides the toolchain, and the assembler runs Podman to build
layers. Neither helper image goes on the device. Most release programs use thin
link-time optimization. The release compile builds the tilolang tools once.
`os-compiled-apps-release-{arch}` adds the app plan, sources and translations
from the checkout to the native tools and runtimes. A change confined to
a package such as Weather can reuse the native compile. Changes to a
fallback surface embedded in the daemon, such as Calendar or Settings,
still rebuild it. Relinking a system program can reuse the packaged apps.
The cold build stages its own sources independently.

Terminal needs an environment even on the first boot offline. For each CPU
architecture, a `vX.Y.Z` or `vos-runtime-<date>` tag builds a filesystem from
that architecture’s frozen RPMs. The runtime tag requires both snapshots to
be published already. It leaves the CLI, SDKs, server and Lounge alone.
Before signing either package, the publisher checks both build
records against their respective verified RPM digests. The two digests can
differ. The publisher bundles the signed packages into a multi-platform image.
On the tag, `release-env-runtime` publishes the index before
`os-release-runtime` resolves it. Branch builds only look up the existing
index. One check verifies the signature and both platforms, then passes
the same digest to the two native payload builds. Each installs its own
package. [Check the offline runtime](imager-release-operations.md#check-the-offline-runtime-before-a-release-build)
before requesting a full build. `image-env-runtime-preview` rehearses both
native installations with one disposable publisher. On a release tag the
same checks install the sealed packages before the index is built.

The greeter inside the initial RAM filesystem has its own dependency set
and uses full link-time optimization to keep it small. On t,
`os-compile-boot-release-{arch}` builds it alongside the main compile.
`os-compiled-image-release-{arch}` combines it with the system programs.
The independent rebuild also compiles the greeter and desktop in parallel.
In each ARM64 release sandbox, Cargo builds the desktop and the thin apps
concurrently in separate profile directories. The thin apps and their shared
runtime still resolve together. On x86-64 these two builds run in sequence.
A third job, `os-release-recompile-chromium-{arch}`, uses the pinned CEF
archive to rebuild the browser host and its Rust blocker in a fresh sandbox.
All three bypass compiler caches. If only the installer changes, t can
reuse the complete independent browser build. A change to its host source,
blocker, SDK or build recipe triggers a fresh independent build.
The browser joins the second set of apps
at packaging time. The greeter joins the system programs at image assembly.
The resulting image must match the first image’s digest.

[The layer builder](../os/image/build-layer.sh) records the files each stage
adds or changes. Packages supply system libraries and utilities. The kernel
stage installs the selected kernel and hardware files. System adds services
and configuration. Trust sets the update authority. The image stage installs
the payload and system components, builds the initial RAM filesystem and boot
artifacts, and checks the resulting filesystem. Composition adds the desktop
programs last, after checking the daemon and session for development overrides.

| What changed | What can be reused |
| --- | --- |
| A welcome screen or app | The base, packages, kernel and system layers. Repack changed app content and check the resulting image. |
| Only a desktop program | The image below the desktop programs, if its inputs are unchanged. Compose the new program into the image. |
| A kernel or board firmware | The architecture's package layer and compiled programs when unchanged. Rebuild from the kernel up. |
| The CPU architecture | The recipes and architecture-independent assets. Resolve native packages and compile for the new CPU. |

A board can have a separate update series. For example, `lenovo-83ed` reuses
ARM64 packages and programs, shares the Snapdragon kernel and system layers,
then builds its own trust and image layers. A [hardware profile](../os/hardware/profiles/)
describes a device. Check `release_boards` in the layer definitions for
separate release builds. Device qualification still requires real hardware.

The shared ARM64 and Apple development bases use the OS image’s clock.
A commit that changes only a board profile or disk verifier can reuse those
bases. The final board build sets the revision and update origin. It checks
the exported revision and filesystem layers before installing the disk.
The generic development VM still uses commit time to order its updates.

For example, an Orange Pi 5 Max development disk takes two parallel paths on
ARM64. The desktop and system build feeds `os-board-base-aarch64` while
`os-rockchip-loader-orangepi-5-max` builds Trusted Firmware-A and U-Boot.
Run just the loader check when changing its configuration. The full
`os-board-sd-orangepi-5-max` check reuses that result if its inputs match.
Assembly checks the loader against the selected model and writes both boot
stages ahead of the EFI system partition.

An x86-64 worker can then [verify the disk](../tools/ci/publish/board-media.sh)
without running ARM code. It compares the boot stages with the loader bytes,
checks the embedded device tree against the ARM64 kernel build and exports
the compressed disk with its checksums. [Booting the matching board](../os/hardware/README.md#development-sd-images)
is still necessary to check display, input and networking.

For Raspberry Pi changes, start with `t test os-raspberry-pi-boot`. It
writes the pinned firmware and a test kernel image to FAT32, reads them
back and tries a mismatched image. It runs on x86-64 without compiling
the desktop. For a Pi 500, follow with `t test os-board-sd-raspberry-pi-500`.
The ARM64 builder adapts the kernel’s Pi 5 D0 device tree for the Pi 500.
The x86-64 verifier repeats that step from the original kernel layer and
compares the result with the tree embedded in the installed kernel image.

The [development board list](../os/hardware/development.toml) selects the
USB or SD export for each model. Adding a development board leaves the
shared compiler and image layer recipes unchanged. The Lenovo 83ED and Orange Pi 3B v2.1
channels refresh on idle workers. Other listed development builds run on
demand with `publish-os-board-<board>` on main.

The [disk publisher](../tools/ci/publish/board-download.sh) keeps two
versions under `tilo-vm-disk-latest`, `aarch64-<board>` and
`aarch64-<board>-alt`. The install guide selects the highest `generation`
(number and source commit), written after all files including `revision`.
Before the first rotation it uses the original version. If an upload fails,
retry the job. It replaces only the inactive version.

An immutable claim at `tilo-vm-disk-lock/aarch64-<board>/revision` prevents
concurrent writers. If a publisher was killed before cleanup, check its
commit and confirm in `t jobs` that no publisher for that board is running
before removing the stale lock version from Forgejo.

Paired Macs take a separate path through the 16 KiB kernel and
`os-apple-base-aarch64`. The [Mac development list](../os/hardware/apple-usb.toml)
feeds the same disk exporter and development publisher. For an M1 Mac mini,
`t test os-apple-usb-j274` checks the kernel, filesystem size, external boot
entry and disk. On main, `t dispatch --repo tilo --ref main publish-os-board-apple-j274`
publishes that model on demand. Use the exact board ID from the
[Mac table](../os/hardware/README.md#apple-silicon-development).
The disk relies on the paired bootloader to supply the device tree. It
cannot prepare the Mac from macOS. Physical startup and recovery still
need to be tested on each model.

Once the board build finishes, the OCI size check and media export can
run in parallel. To check both through t, name both jobs in one run,
for example `t test os-board-size-rock-5c os-board-sd-rock-5c` or
`t test os-apple-size-j274 os-apple-usb-j274`. Publication requires both
to pass, along with the ARM64 development check and OCI signing.

The development publisher takes the QCOW2 and its USB or SD export from
one installation. Two installations of the same commit can have different
filesystem IDs. Before moving any
tags, the publisher checks the source disk hash, board, revision, OCI digest
and export checksums. Rockchip packages include the bootloader sources and firmware
license. Raspberry Pi packages include the U-Boot source RPM and licenses. It uploads `revision` last. While that file is
missing, the package is incomplete.

The development signature covers the OCI image. The downloadable disk
checksums detect corruption but do not authenticate the disks. These builds
stay outside the signed Imager release catalogue.

An OCI image describes the system files. Installing it creates partitions
and filesystems and binds the boot image to the installed filesystem digest.
The live installer is itself a bootable system. Its target is the OS the
person will keep. The [Imager guide](imager-release-operations.md) explains
how the target is selected and how to check the installer host in isolation.

## Building the OS on one machine

`tools/ci/build-os.sh` builds a commit's OS on one x86_64 or aarch64 machine with podman, such
as a remote build machine: the OS image (`image`, every layer of os/image/layers.toml), the
installer medium (`medium`), the development image (`dev-image`) and a board's sealed image
(`board <name>`), each after what it needs, with the stores, build directories and compiler
cache kept in the directory it is given. It is the only definition of these steps:
`tools/ci/signin-e2e-builder.sh` takes the image and medium from it.

## OS releases

### How one source tree becomes several systems

Start with the CPU architecture. The x86-64 and ARM64 builds each use a
pinned base, a frozen RPM snapshot and a matching toolchain. Each produces
system programs and a separate app payload. The payload includes the apps,
their runtimes and language packs. Its cache key follows the files it packs,
so relinking a system program alone can reuse the packed apps.

Then choose the hardware. Read [the layer list](../os/image/layers.toml)
from the bottom of the stack up. For example, the LCD and OLED versions of
the ThinkPad T14s Gen 6 share the first three layers.

| Layer | What goes into it | What determines the choice |
| --- | --- | --- |
| `packages` | Base system packages | CPU architecture and package snapshot |
| `kernel` | Linux kernel, modules and packaged firmware | Platform, such as Snapdragon |
| `system` | Services, policy and system files | Platform |
| `trust` | Public verification keys and registry policy | Board and release channel |
| `image` | Tilo programs, apps, board firmware, update origin and boot files | Exact hardware profile, including the device tree |

The panel matters at boot. A different device tree tells Linux which
display to drive, even when both machines run identical ARM64 programs.
Check [the hardware profiles](../os/hardware/README.md) before choosing
media. Macs and single-board computers also have their own boot requirements.

The result is an OCI image. An installer turns that filesystem into a
bootable disk. The generic release index pairs the two CPU architectures
under one generation. It does not select a laptop panel, prepare a Mac's
boot chain or put a board's bootloader at the right location on an SD card.

### Qualify and publish a release

Before building, run `python3 -I tools/ci/imager_preflight.py --os-tag vos-2026.12.21.2`
with your proposed tag. On a trusted host, an operator can add
`--server-config-stdin` and supply the server TOML on standard input to
check grants. Without it, the grant check stays open and the command exits
nonzero. Read the affected job names. The generic index, Dell XPS 13 9345 and both ThinkPad 21N1 panels publish
to `registry.tilo.so` via OpenID Connect. The Yoga 83ED imports a separate
firmware bundle. Its publisher needs `REGISTRY_TOKEN` on the protected tag
to write to `code.tilo.so`. A missing Yoga grant affects that model alone.

For an OS-only release, tag the reviewed release branch with a new protected
tag such as `vos-2026.12.21.2`. The last number identifies the attempt.
The build reads the signed registry history to choose one generation for both architectures.
A coordinated release can use its `vMAJOR.MINOR.PATCH` tag instead.

Use `t dispatch sign-os-release --repo tilo --ref tag:TAG --publish` to
exercise production signing alone. This uses the release keys and writes
public transparency records. It leaves registry tags untouched. For a
rehearsal with disposable keys, use the two `os-release-rehearsal-{arch}`
checks instead.

For a reviewed tag, rehearse both generic images and their independent
rebuilds in one run before publishing that same tag.

```sh
t dispatch os-release-rehearse --repo tilo --ref tag:TAG
```

This prints two rehearsal receipts. It uses disposable keys and leaves the
registry unchanged. A trusted tag dispatch puts the shared builds in the
stable cache, where publication can reuse them. Production signing and the
boot test of the signed disk still run separately. For work before tagging,
use `t test` with the targets below.

When qualifying both generic images and all four Snapdragon targets, request
the rehearsals and independent rebuilds together. From the candidate commit
in Bash, run

```bash
t test --rev HEAD --detach \
  os-release-{rehearsal,reproduce}-{x86_64,aarch64} \
  os-release-{rehearsal,reproduce}-{lenovo-83ed,lenovo-21n1-lcd,lenovo-21n1-oled,dell-xps13-9345}
```

Use `t follow --phases RUN_ID` with the returned ID. All five ARM64 images
share the independent browser build. For one laptop, name just its two
checks.
The board rehearsals verify assembly and packaging. Boot, display and
recovery still need testing on each physical model.

If a release compiles again after a rehearsal, check the publication run
with `t why-miss --run RUN_ID --check os-compile-release-aarch64`. A changed
file or build image can explain a miss. If the keys match, check which
cache holds the result. Protected release tags read only the stable cache.
An identical result from a working tree or `main` cannot supply a release.
Use the same command with `os-chromium-aarch64` for the shared browser build.

To publish, substitute the reviewed tag for `TAG` in
`t dispatch publish-os-release --repo tilo --ref tag:TAG --publish`.
This includes signing and advances `latest` even for an OS-only release.
Only a final `vMAJOR.MINOR.PATCH` adds the numeric version alias. Save
the publication run's receipts for [installer selection](imager-release-operations.md#select-the-os-before-tagging-the-installer).
Signing can run again, so take the digests from those receipts. The generic
ARM64 image alone does not qualify any laptop or board.

After qualifying an individual laptop, publish its own signed series with
`t dispatch publish-os-release-BOARD --repo tilo --ref tag:TAG --publish`.
Replace `BOARD` with the exact profile, including the panel on a ThinkPad.
Record its receipt separately. Its generation belongs to that profile alone.

A retry can finish a native child upload when the digest matches. Once the
index generation or a board's commit or generation tag exists, the publisher
checks the stored signatures, attestations and every requested tag before
issuing a receipt. A missing tag or a newer `latest` stops the retry. Check
the registry against the release digests before planning another attempt.
Never move `latest` back to make an old release pass.

The checks run `tools/ci/publish/os-release.sh` in stages:

- The release image (os/image/build-layer.sh with `TILO_OS_FLAVOUR=release`) is the
  development image's layers (os/image/layers.toml) with those marked `release` built again
  from a thin-LTO compile and with the registry owner's key (os/publication.env).
- Before the seal, `sign-os-loader-{arch}` (`sign-boot-loader.sh`, and
  `sign-os-loader-lenovo-83ed` for a board) signs the image's systemd-boot with the same
  EFI key and adds its `.efi.signed` companion, which `bootctl install` copies to the ESP;
  the signature has to be inside the image the seal describes, so it cannot be added to an
  installed disk afterwards.
- `install` checks the image and installs it in a VM, sealing its UKI with
  the composefs digest the install computes. For each generic image, `seal`
  boots that disk through a private overlay on the worker’s KVM. This keeps
  nested virtualization out of the image import and disk installation.
  Signing requires both steps. Hardware-specific kernels need their own
  device trees and cannot be booted on the generic virtual machine.
- The next VM receives the sealed image as an OCI layout. It keeps the
  installed image configuration and reuses compressed layers after checking
  that the original filesystem layers still appear in order at the start of
  the image. Look for `TILO_SEAL_TIMING` in the install log to distinguish
  the initial import from this export.
- For encrypted installs, `prepare-install` keeps the ordinary boot entry
  intact and prepares a second UKI under `/boot/tilo-target`. Both identify
  the same composefs tree. The second also mounts the partition labelled
  `TILO_BOOT` at `/boot`. Its command line is part of the PCR 11 measurement.
  The installer checks the signed target before changing partitions, then
  verifies the copy on the EFI system partition against the installed
  generation. The live medium and the installed OS can be different generations.
- `sign-boot` signs every UKI with the EFI key and the target's PCR 11
  prediction for its generation with the PCR authority, both in KMS
  (tools/signing/boot-signer.sh), over what the seal left: no code of the image runs while
  it holds the keys. `apply` verifies those signatures against the pinned
  keys, adds them under `/boot` and installs the image again to prove the seal holds.
  For generic images, `os-release-boot-{arch}` boots this second disk in a
  private KVM overlay while inventory runs. Both architectures must reach
  an interactive greeter without failed units before the index is built.
  The rehearsals exercise the same boot path with disposable signatures.
  These boots do not prove that a physical machine trusts the signing key.
- `inventory` checks the resulting archive digest, scans it with Syft and
  writes the SPDX SBOM and SLSA provenance. It runs outside the installer
  VM so a scan can use more memory or retry from the same signed image.
- Both release compiles use fresh Cargo profiles in separate sandboxes at
  the same absolute paths. Both bypass compiler caches because the compiler
  wrapper affects Rust metadata. Unchanged checks can reuse complete outputs.
  The initramfs greeter builds in parallel with the desktop. Its own cold
  build joins the independent image at assembly. App packaging can start
  once both desktop and browser builds are ready.
  Each build stages its own app binaries, manifests and language packs.
  Catalogue discovery walks the source tree in those short staging jobs.
  Packaging depends on the files they produce, so an unrelated guide edit
  can reuse the packaged output.
  One isolated VM packages the two builds separately with layer reuse disabled.
  Each pass packs and signs the apps once. The app store and runtime stages
  both read that pass’s `apps-payload` image by its local image ID.
  It generates a temporary key for each publisher (apps, native runtime and
  browser) and uses the same keys for both passes so signatures can match.
  Private keys stay in the VM. These keys cannot sign an OS release.
- `reproduce` uses the second payload and fresh layers to rebuild each image.
  In a run covering several Snapdragon models, `os-release-rebuild-snapdragon`
  builds a second base, tools, packages, kernel and system once. Each model
  uses those independent inputs to rebuild its own trust and image layers,
  then compares the whole image with its original digest.
  On success the check saves the matching digest in `reproduce/digest` and
  discards the duplicate image. A mismatch fails the check and leaves
  `reproduce/diff.txt` as evidence. Preview builds skip this second pass.
- `index` joins the two native archives offline. For each platform it checks
  the child manifest digest, generation, base and kernel against that build’s
  provenance. The index records each architecture’s kernel and frozen RPM
  snapshot separately. Its build clock is the later of the two image clocks.
- `sign` signs both images and their index with the release
  key in KMS, and attests their provenance and a freshness statement valid for a day,
  each with a transparency-log entry. `publish` publishes each image as
  `gen<N>-<arch>`, the index as `gen<N>`, on a final version tag as `<version>`, and last
  `latest`. An existing `gen<N>` never moves. After an interrupted upload,
  a retry checks the native image digest before resuming signature and
  attestation verification. A conflicting generation or an inconclusive
  registry lookup stops publication before the index can advance.

The generation is the next one of the signed published series
(os/dev/next-generation.sh), and the image carries it. A series starts with
`gen1`: `next-generation.sh` reads an absent repository as empty only under
`TILO_ALLOW_EMPTY_SERIES=1`, and only when the registry authenticated the read
and answered "name unknown". A genuinely absent repository, a deleted or
renamed one, and an unreadable one are otherwise the same answer, so the
first publication is published from a tree whose generation was allocated
that way on purpose with no signed series to read. The rehearsal uses
`preview-apply` to sign the boot files with disposable keys and verify the
install. Then `rehearse` inventories the resulting archive, signs the image
and publishes into a local OCI layout without credentials.

## Server OS releases

The server OS (os/Containerfile.host) releases through one check, on a release tag or when
someone dispatches it there:

```sh
t dispatch publish-host --ref tag:vX.Y.Z --publish
```

It builds what it needs and refuses to publish anything else: the server's programs
(`host-binaries`), their base (`host-base`: the mirrored bootc base, the frozen package set,
Firecracker and the tools that seal a UKI) and the image above it (`image-host`, carrying the
generation `generation-host` reads from the server's series), its boot loader signed into it
with the release EFI key (`sign-host-loader`), its UKI sealed with the composefs
digest its install computes (`seal-host`); it proves the image in a container (`test-image-host`) and by installing and
booting it under Secure Boot in a VM (`host-assurance-x86_64`); `sign-host-boot` signs its UKIs
and PCR 11 prediction with the EFI and PCR keys in KMS and `apply-host-boot` adds them, verified;
and `sign-host` signs it with the release key in KMS, with a transparency-log entry, and attests
its provenance. `publish-host` pushes it to `registry.tilo.so/tilo/tilo-host` as `sha-<commit>`,
as `gen<N>` once, as `<version>`, and as `latest` only for a final version tag; a published tag
is never moved. An image built from an RPM set no
release published is refused by signing, so a release installs from a published package set.
The image's container policy admits that repository, verified with the release key
(`tools/signing/release_trust.py`), so a server installed with it as its update origin
(`bootc install --target-imgref registry.tilo.so/tilo/tilo-host:latest`) updates from it.

`t dispatch host-release-rehearsal --ref BRANCH` rehearses the boot signing, signing and publishing
path with throwaway keys into a local OCI layout, verifying the published image as its consumers do, with no
credentials. It proves the release steps; it publishes nothing.

## The server's iteration loop

The server image is split so that a change to one program does not rebuild what the frozen
package set decides. `host-base` installs the packages and Firecracker and changes only when the
snapshot, the base or the package list does; t serves it across commits that keep them.
`image-host` copies the built programs and the files that name them onto it, so a change to one
program costs that compile and one copying layer, not the package set again. Both are dated by
the newest commit that changed their own files
(`tools/ci/publish/source-date.sh`), so a commit that changes neither is answered from t's cache
rather than rebuilt.

The loop for a change to a server program, a libexec script or a unit file:

```sh
t test test-image-host host-assurance-x86_64
```

`host-binaries` relinks the changed programs (the builder's compiler cache keeps a one-crate
change at a relink), `image-host` lays them on the cached base, `test-image-host` checks the
image in a container, `seal-host` seals it, and `host-assurance-x86_64` signs it with throwaway
keys, installs it and boots it under Secure Boot, proving the verified boot, the services, the
health verdict and the rollback. Nothing is signed with a release key or published on this
path. A local machine builds the same layers with `os/build-host.sh`, which takes the patched
bootc the image ships from `os-tools-x86_64`'s output, the one build the desktop image uses too.

The development server image a dev VM runs as a server is that path's own, and never waits for
the release image: `image-host-dev` builds the server image's stages on the cached `host-base`
and then the additions of `os/Containerfile.host-dev` (the runtime that runs the device's
steps, the dev-VM CLI, their units, base.json). Its programs come from `host-binaries-dev`, which compiles the server image's
`os/components.toml` components and the dev additions without LTO, as the development OS is
compiled, so the compiler cache keeps a one-crate change to that crate's compile and the links
instead of the release image's whole-program ones. `test-image-host-dev` proves the sealed image
in a container, and `server-installer-medium-dev-x86_64` builds the medium that installs it.
When t is idle, `sign-dev-host` signs main's sealed image with the development key and
`publish-host-dev` publishes it as `registry.tilo.so/tilo/tilo-vm:server-sha-<commit>`, moving
`server-x86_64-ci` to it only forward along main. That tag is the development server's channel:
the medium names it as the installed server's origin, the image's own policy accepts the
development key for that repository, and `tilo-update-channel` offers `dev` (the default) and
`stable`, the server's releases, to a development server, while a release server follows stable
alone.

## Dev VM disks

When changing the host scripts that drive a VM, try
`t test os-acceptance-published-aarch64 --input tracks=notes` or
`t test os-acceptance-published-x86_64 --input tracks=devices`.
These checks download the last published development disk for that
architecture, verify its checksum and boot it with the current test scripts.
The log names the disk revision. This skips the OS build, so guest changes
in your checkout will be absent. Use the lean checks below for those changes.
The full desktop and splash tracks need the matching local image layout.

For first use and joining a second device, run
`t test os-acceptance-lean-aarch64 --input tracks=devices`. The first
desktop creates a note and issues a code in Settings. The second computer
redeems the code before sign-in. Its desktop must find the first computer's
note and create a reply that the first computer can find. A separate
keyboard check types a new note on the second computer and checks that
Notes reports it saved. Use
`tracks=desktop` for the installed session, or omit the input to run both.
For a change to the desktop CLI, `--input tracks=admin` runs just the
sign-in, first use and device admin actions. To check the first edit, run
`t test os-acceptance-lean-aarch64 --input tracks=notes`. It cancels a password
prompt, runs the admin actions, creates a note, checks the app host’s account and
types through the VM keyboard. It reads back the sentence and checks that
Notes reports it saved. It then opens fresh notes to check that Tab nests
a paragraph and that pasting a PNG from another app creates an image with
a stored content address. For sustained typing, use `--input tracks=history`.
It types 2,000 characters, checks the save, reopens the note and times the window’s
History action until a change has controls a screen reader can use.
Use `--input tracks=input` to plug in a keyboard, type into search by touch,
dismiss search and lock with a newly connected keyboard. The check reads
the protected password field and verifies the desktop returns after unlock.
Use `--input tracks=browser` to type a local URL through the guest keyboard
and check both the page request and the title a screen reader reads back.
It also duplicates a Browser tab with Super+T, checks keyboard focus in
the duplicate and closes each tab separately.
Use `--input tracks=updates` to check packaged launches, an update from a
test registry, rollback, the App Store and command help in Terminal.
For changes to command history, start with
`t cargo test --locked -p tilolang-tilo --test it_more terminal::cases::a_finished_run`.
It checks that the actions which recorded a command and its history entry
are declared as their producers in the package a peer receives. The installed
check also exercises the shell service and the workspace's write permissions.
Use `--input tracks=flatpak` to
find a Flathub app in Search, review it in the Store, install it, open it
and remove it while keeping its data. This needs network access to Flathub.
On ARM it also checks that the Store explains why an x86-only app cannot run.
Run each focused track alone. The full desktop track includes these checks
and exercises the other installed apps.
The same checks run on x86 with `os-acceptance-lean-x86_64`. Each run
boots fresh overlays. The underlying disk can be reused across commits
when its inputs are unchanged. It keeps the base image's model catalog.
Only `os-acceptance-{arch}` checks the commit-stamped disk for publication.

Run `t test os-dev-baseline-aarch64 os-dev-baseline-x86_64` to check which
published disks the update tests will boot. Each lookup checks the latest
main packages for a matching architecture and a qcow2 download. It runs
without building an image or starting a VM. A new architecture needs its
first disk from `publish-os-dev-disk-{arch}` after `os-acceptance-{arch}`
passes. Acceptance boots a fresh disk and can run before publication.

Run `t test os-dev-check-aarch64 os-dev-check-x86_64` to test upgrades.
Each job verifies the published disk's checksum and boots a disposable overlay
on native KVM. The job runs the pinned registry on loopback beside QEMU.
The log reports download and registry preparation times separately from boot.

The guest stages the new image with bootc. It can apply the first update live
or defer it until restart. After restart, the check verifies the booted digest,
greeter input and the device's boot assessment. A second update adds a probe
file that must appear with the expected checksum without another restart.

Once the upgrade passes, `tools/ci/publish/os-dev-publish.sh image` can publish
that architecture's development image to its channel.
A device falls back by itself from an image that does not boot, so the heavier
`tools/ci/publish/os-acceptance.sh` (devices, the desktop's journeys, the splash) checks a
release without holding back the dev channel. It boots overlays of the disk
`tools/ci/publish/os-dev-disk.sh` installed (a 64 GiB sparse disk, `os/dev/build-image.sh`,
never booted itself), which `os-dev-publish.sh disk` publishes once it passed. The OS image goes to
`registry.tilo.so/tilo/tilo-ci:main-<sha7>-<arch>`, a development-only repository that
production policy (`os/etc/containers/policy.json`) rejects, which
`tools/policy/check_dev_image_contract.py` keeps so. Dev images are never
signed with the OS release authority: each is signed with the development key
(`keys/cosign-dev.pub`, main only), which `os-dev-publish.sh` attaches.

`os/dev/publish-dev-disk.sh` then writes, for one architecture:

- `registry.tilo.so/tilo/tilo-vm:<tag>-<arch>`: the dev image child, signed, pushed by
  `tools/ci/publish/os-dev-publish.sh`, which moves `tilo-vm:<arch>-ci`, the architecture's dev
  channel, forward to it. Installed disks follow that tag.
- `registry.tilo.so/tilo/tilo-vm:<tag>`: an OCI index of every child of `<tag>`
  published so far. It is rebuilt from the child tags, and each job repeats
  that until a fresh read agrees, so it grows from one architecture to both
  without either job waiting. `latest` follows the newest revision's index, only forward, for `main` and
  release-tag runs.
- `tilo-vm-disk/<tag>/tilo-vm-<tag>-<arch>.<format>` in the generic package
  registry, each with a `.sha256` sidecar. qcow2 uses zstd-compressed clusters,
  which UTM and libvirt read directly.
- `tilo-vm-disk/<tag>/tilo-vm-disk-<arch>.json`: the tag, architecture, source
  revision, image and base digests, the ARM64 direct-boot companion files, and
  one entry per disk with its format, URL, SHA-256, size and virtual size. It
  is written last and is the commit point for that architecture: an
  architecture is published once its file exists, and a job whose file exists
  has nothing left to do.

`<tag>` is `main-<sha7>-ci`.

To fetch a disk, use a Forgejo token with package read access:

```sh
base=https://code.tilo.so/api/packages/tilo/generic/tilo-vm-disk/$TAG
curl -fsSL -H "Authorization: token $FORGEJO_TOKEN" "$base/tilo-vm-disk-x86_64.json" -o tilo-vm-disk.json
url=$(jq -er '.disks[] | select(.format == "qcow2") | .url' tilo-vm-disk.json)
sha=$(jq -er '.disks[] | select(.format == "qcow2") | .sha256' tilo-vm-disk.json)
curl -fL --retry 3 -C - -H "Authorization: token $FORGEJO_TOKEN" "$url" -o tilo-vm.qcow2
echo "$sha  tilo-vm.qcow2" | sha256sum --check --strict
```

To find the current tag, read the `org.opencontainers.image.version` label of
`tilo-vm:latest`, for example
`skopeo inspect docker://registry.tilo.so/tilo/tilo-vm:latest | jq -r '.Labels["org.opencontainers.image.version"]'`.

## Forgejo-specific rules

- Do not add `permissions:`. Forgejo ignores it; repository capabilities belong
  in Authorized Integrations. OIDC jobs use `enable-openid-connect: true`.
- Container images live on `registry.tilo.so/tilo/<image>`. Anyone may pull
  them, so job containers and pulls carry no credentials. A job that pushes
  logs in the way GitHub workflows log in to ghcr: `docker/login-action` with
  `registry: registry.tilo.so`, `username: ${{ github.actor }}` and
  `password: ${{ secrets.GITHUB_TOKEN }}` (or `podman`/`skopeo login` with the
  same values). The registry's token service checks the job token against the
  forge. Board (Lenovo) images and firmware use `code.tilo.so`. An explicit
  `allow_public_lenovo_firmware` dispatch may publish them under the public
  `tilo` owner while the board release is being brought up; other runs still
  require a private owner.
- Desktop payload publication (t's `publish-desktop-payload`, dispatched on
  `main`) writes the immutable payload with the CI account's package token
  (`secrets.REGISTRY_TOKEN`) and advances the `TILO_DESKTOP_PAYLOAD_*` channel
  variables with the repository-scoped `secrets.RELEASE_TOKEN`; it needs no OIDC.
- Keep remote actions pinned to full commit hashes.
- Use the v3 artifact actions (or Forgejo's patched v4), because upstream v4's
  GitHub Artifact API is not compatible with this instance.
- Use artifacts for jobs in one workflow and the generic package registry for
  outputs consumed by later workflow runs.

## Snapdragon laptop releases and updates

The four ARM64 release builds share packages, application binaries, the
kernel and the system layer with Fedora’s Qualcomm firmware. Each
has its own device tree, update origin, signed release history and size check.
The two ThinkPad panels are separate targets even though both report 21N1.

| Laptop | Release target | Firmware source |
| --- | --- | --- |
| Dell XPS 13 9345 | `dell-xps13-9345` | Signed RPM snapshot |
| ThinkPad T14s Gen 6 21N1 LCD | `lenovo-21n1-lcd` | Signed RPM snapshot |
| ThinkPad T14s Gen 6 21N1 OLED | `lenovo-21n1-oled` | Signed RPM snapshot |
| Yoga Slim 7x 83ED | `lenovo-83ed` | Signed RPM snapshot and pinned OEM archive |

Run `t test os-layer-system-release-snapdragon` to build the shared layers
once. For an individual model, `t test os-layer-trust-release-lenovo-21n1-oled`
also checks the update origin of the OLED panel variant. Once the signed
runtime is published, `t test os-release-rehearsal-lenovo-21n1-oled` also
assembles the image, checks its size, installs to a disposable disk and
rehearses publication locally. This cannot establish that the laptop boots,
that the panel works or that recovery succeeds. Keep physical qualification
separate from the release build.

The release checks use `release_boards` in `os/image/layers.toml`. Publication
is an explicit dispatch on a release tag. Each release retains immutable
`<board>-<source>` and `<board>-gen<N>` tags. The Yoga uses
`code.tilo.so/tilo/tilo`. The Dell and both ThinkPad panels use
`registry.tilo.so/tilo/tilo`.
The updater uses `<board>-latest` only for discovery. It verifies the exact
digest, build provenance, model and firmware source, freshness and both
immutable tags before any owner endorsement or measured boot checks.

The XPS and each ThinkPad panel start at generation 1. A latest tag
without its generation history stops allocation. The Yoga predates the
series and already shipped generation 1 images. Its empty series
starts from one of them, pinned by digest as `TILO_LENOVO_SERIES_SEED` in
`os/publication.env` and verified as this board's signed generation 1
(`os/dev/board-generation.sh`): the build allocates generation 2, and the publication tags the
seed as `lenovo-83ed-gen1` and `-latest` before it publishes. There is no fallback to tag order,
commit counts or timestamps. Missing or conflicting history refuses allocation.
Generic OS generation allocation and Orange Pi one-off publication are unchanged.

This publication prerequisite does not change an installed immutable board
origin, authorize a new owner endorsement, or retire retained development
cohorts. On-device successor selection and compatible cohort retirement must
be qualified before claiming the ordinary Updates button delivers this series.
