# Tilo Installer release operations

The standalone **Tilo Installer** is released by t. Existing package IDs,
filenames and tag prefixes keep `Imager` for compatibility.

## Testing installer builds on main

Wine checks the x86-64 Windows installation, shortcut and removal.
Launch the installed app on Windows to check its interface.

| Platform | Built and packaged | Installation check |
|---|---|---|
| Linux x86-64, ARM64 | `package/linux-{arch}`: tarball and AppImage, `package/flatpak-{arch}` for Flatpak | `install/linux-{arch}`: each one in a clean image (`tools/ci/linux-imager/install.sh`) |
| Windows x86-64, ARM64 | `build/windows-{arch}`, `package/windows-{arch}`: portable `.exe`, `.zip`, setup `.exe` | `wine/windows-x86_64-install` |
| macOS Apple silicon, Intel | `package/macos-{arch}`: `.zip`, `.dmg` (Intel cross-built on Apple silicon) | `install/macos-{arch}` (Intel under Rosetta) |

For a change to the [Linux instructions](installer-linux.md) or launcher,
run `t test package/linux-x86_64 package/linux-aarch64`. Each package uses
the matching `build/linux-imager-{arch}` binary. A packaging edit can reuse
that compile without fetching the Flatpak SDK. Release tags always rebuild
the installer with the tag’s own catalogue and internal installation checks.

The native and Flatpak builds run in parallel. Use `t test package/flatpak-aarch64`
to exercise just the ARM64 sandbox and its device probe. Use `t test install/linux-aarch64`
to install all three packages together in a separate VM.

`medium/disk-{arch}` builds and verifies the bootable installer disk.
`medium/cycle-{arch}` requires three independent VM runs on that disk.
For a first-login change, run `t test medium/cycle-erase-x86_64`.
For partition changes, use `medium/cycle-prepared-alongside-{arch}` or
`medium/cycle-guided-alongside-{arch}`. Each job retains its own failure
screens and serial logs.

On main, `medium/imager-{arch}` converts the disk once. Compression and
USB-free export read the same raw image in parallel. Each must pass its own
checks before the job collects their outputs. The `release-assets/imager`
dry run gathers these files and the native
packages, then checks completeness and checksums without publishing anything.
For a [candidate rehearsal](#select-the-os-before-tagging-the-installer),
use the versioned packages built by `release/medium-{arch}`.

## Check the host installer before building a disk

Run `t test imager-tests-x86_64 imager-tests-aarch64` for the Linux hosts.
These suites use disposable VMs so staging tests can change file ownership
and prove that a different user's record is refused.

For the image chooser, run `t test imager-journey-screenshots --input screens=source`.
It exercises the keyboard path, file chooser and native drop events, including
the case where the checksum list arrives first. The light and dark screenshots
show the available images and how a local checksum match appears.

Run `t test wine/windows-x86_64-tests` for the portable Windows checks.
Wine cannot supply the volume information required to save setup choices
and staging records. The headless Wine build exercises the storage controls
with keyboard and pointer input, but lacks Vulkan for the pixel checks.
Run `t test imager-journey-screenshots` for the rendered frames on Linux.
On Windows workers, run `t test windows/x86_64-imager`
and `t test windows/aarch64-imager` for the full suites without Wine's
exclusions. Neither suite qualifies a physical laptop for a disk install.

On Windows ARM64, also open the x64 installer under emulation. With both
architectures in the catalog, verify the reviewed internal bundle is ARM64
and the loader is `\EFI\BOOT\BOOTAA64.EFI`. With only an x64 bundle,
setup must refuse the internal install before changing the disk.

For a change to the Windows daemon or app runtime, run
`t test build/windows-runtime-aarch64 build/windows-runtime-x86_64`.
Both checks cross-compile the daemon, app host and platform tests on Linux.
The x86-64 build also packages the daemon and the tilolang runtime with its
media libraries. Run `t test wine/windows-x86_64-daemon` for the portable
platform tests and a request to the shipping daemon over its named pipe.

`t test wine/windows-x86_64-runtime` adds first sign-in, installation of
both packages and playback in Video. Wine currently stops at sign-in
because it cannot prove the identity is stored on a local disk. The app
store starts only after sign-in, so playback remains unverified. Run
`t test windows/x86_64-platform` on native Windows for the full storage
and access checks. Installer-only edits can skip these builds.

Run `t test build/macos-imager-check-aarch64 build/macos-imager-check-x86_64`
to type-check both Mac installers on Linux. The checks use the same features
as the DMGs. They skip linking, packaging and launching the app.

For changes to the ARM guest launcher, run `t test build/macos-vm-check-aarch64`
to check the Mac host CLI on Linux. Then run the [installation scenario](../tools/tilo-vm/guide/scenarios.md)
on Apple silicon to exercise QEMU and the firmware installed on the host.

On Apple silicon, run both `install/macos-aarch64` and `install/macos-x86_64`.
With both architectures in the catalog, open the standalone writer in
each app. Both should offer the same USB images, including under Rosetta.
Choose x86-64 for an Intel or AMD PC, then check that **Made for** still
names x86-64 at write confirmation. Repeat for ARM64. Check that guided
setup with a known destination offers only that destination’s architecture.
Booting Tilo on a particular model still requires separate verification.

### Check a Snapdragon destination

On Windows, choose **Make a USB installer**. On a Linux setup host,
choose **On another computer**. Import an ARM64 report on an x86-64
host or enter the model manually. Windows goes straight from the
checked model to drive preparation, without asking for an identity.
To write a file you already have, go back to the Windows start screen
and choose **I already have an image file**. This path leaves model
selection to you.

Check the model against the [hardware profiles](../os/hardware/README.md#build-a-development-disk-for-a-spare-ssd).
Only a matching installer in the bundled release catalog can be offered.
An external development disk is a separate artifact.

| Manufacturer and model | Required panel information | Installer profile |
| --- | --- | --- |
| Dell or Dell Inc., XPS 13 9345 | None | `dell-xps13-9345` |
| Lenovo 83ED | None | `lenovo-83ed` |
| Lenovo 21N1 | LCD | `lenovo-21n1-lcd` |
| Lenovo 21N1 | OLED | `lenovo-21n1-oled` |

Try a catalog with only generic ARM64 media first. Setup should stop on
the destination page, before asking for personal details. Enter just the
model and manufacturer from the table. Open the experimental SSD guide
and check that the download matches the profile, even on an x86-64 host.
For a 21N1, no disk link should appear until you choose LCD or OLED.
Check your Lenovo order for the display type before choosing. Switching
the selection should change the download. To inspect both themes, run
`t test imager-journey-screenshots --input screens=target`.

With a dedicated installer present, check that its profile survives through
write confirmation. Even if the catalog contains only one panel, setup
must never choose it by elimination.

On the laptop itself, an architecture-only internal bundle must leave the
disk, firmware and Windows startup settings untouched. On a ThinkPad T14s
21N1 without a detected panel, the check should explain the LCD and OLED
choice without asking you to edit the scan. Scan the code and confirm
that the Snapdragon guide opens without selecting a disk. To inspect the
compact check screen in both themes, run
`t test imager-journey-screenshots --input screens=check`.

### Verify the offline installer on ARM

On the protected release ref, dispatch `medium/whpx-public-aarch64` for
the Dell, either ThinkPad panel or the generic ARM64 control. Use
`medium/whpx-aarch64` for the Yoga because its firmware requires the forge
credential. Both runs verify the signed image and sign the resulting medium.
Pass each input separately with `--input name=value`.

| Input | Value |
| --- | --- |
| `target_profile` | The exact profile from the table above, or `generic` for the generic ARM64 control |
| `target_image` | The signed board child pinned by digest, or the ARM64 child of the generic index for the control |
| `live_base_image` | The published multi-architecture index pinned by digest |
| `source_revision` | The full commit that built the OS, which can differ from the packaging commit |

The generic live installer writes the selected image alongside an existing
system in a VM. Check that the guest receipt and the signed medium identity
agree on profile, digest and OS revision. `PASS_INSTALL_ONLY` leaves first
boot untested. Keep internal installation unavailable until the matching
laptop has passed hardware checks and the Windows recovery path is verified.

## Check first login before building a disk

Run `t test setup-walk` to walk first login in a headless session. It runs
the device daemon in process and opens the installed apps through the launcher
and sandbox. It skips building the standalone daemon and CLI.

For a keyboard or focus change, run just the path from backup to the desktop.

```sh
t test setup-walk/tilo-session --test setup_walk::keyboard_defers_media_and_takes_the_tour
```

That walk creates an identity in memory, drives the keys the installed guest
uses and checks that deferring optional media leaves the download alone.
Use the full cycle to verify that an interrupted login resumes on disk.

## Check the installer host before building an OS

Run `t test medium/preflight-aarch64 medium/preflight-x86_64` or name just
the architecture you need. Each check uses the same KVM sandbox, QEMU image,
OCR data, native profile encoder and foreign EFI fixtures as the full cycle.
It copies the firmware variables into the VM runtime directory, then writes
a setup profile to a disposable overlay and reads it back.
It needs neither an OS build nor a production signing key.

The first run builds the worker image from the pinned Fedora release.
Subsequent runs reuse it until its inputs change. If a command is missing,
update `tools/ci/packages/installer-cycle.txt` for installer tools or
`tools/ci/packages/qemu-{arch}.txt` for the emulator and firmware.
The cycle runs offline and never installs host packages. Keep the full
installation checks below for encryption, restart and partition preservation.

## Check the offline runtime before a release build

Run `t test image-env-runtime-preview` to rehearse a new runtime before
publication. Both packages share one disposable publisher. Each native
worker installs its package into an empty store without network access
using the OS installer’s checksum, signature and package ID checks.
In a fresh VM, `tilo-ush` starts Bash as an unprivileged user, checks
the shell’s CPU architecture and runs `ls` through `/bin/sh`. A test
workspace serves Terminal’s documents. The check verifies that the new
environment recorded the exact runtime package ID from the installer.
For a single platform, run `t test env-runtime-install-preview-aarch64`
or `t test env-runtime-install-preview-x86_64`. A release tag repeats
both installations with the actual release packages before signing the
OCI index.

For a boot rehearsal before the runtime is published, run
`t test os-preview-seal-x86_64 os-preview-seal-aarch64`. These jobs build the
native release binaries and use the temporary runtime publisher above.
For the complete signing rehearsal, run
`t test os-preview-rehearsal-x86_64 os-preview-rehearsal-aarch64`.
The signer uses temporary keys and writes to a local OCI layout.
Preview artifacts stay out of the release jobs.

To investigate a failure, use `t log --run RUN_ID CHECK` with the check
that failed. Each stage can reuse its predecessors on unchanged inputs.

| ARM64 check (substitute `x86_64` for an Intel or AMD guest) | What it verifies |
| --- | --- |
| `os-preview-install-aarch64` | The image passes its smoke checks and installs to a disk in a private VM. |
| `os-preview-seal-aarch64` | Native KVM boots a disposable overlay of that disk. The greeter accepts input and no system unit fails. |
| `os-preview-rehearsal-apply-aarch64` | The image installs again with test boot signatures and the sealed filesystem digest still matches. |
| `os-preview-rehearsal-boot-aarch64` | KVM boots the second disk with the test signatures and checks the greeter and system units again. |
| `os-preview-rehearsal-aarch64` | The saved archive matches its digest. Syft inventories it outside the VM, then the rehearsal signs and publishes locally. |

For a Snapdragon laptop, use its exact profile, for example
`t test os-preview-rehearsal-lenovo-21n1-oled`. The four profiles share
the ARM64 programs, payload, kernel and system. Each preview checks its
image size, hardware profile, update origin and generation before writing
a local publication receipt. The generic ARM64 guest cannot exercise the
laptop's device tree. Record boot and recovery on the exact laptop and panel.

Run `t test os-release-runtime` before requesting the production image builds.
It resolves the runtime for this checkout, verifies the Cosign signature on
the index and checks for both Linux architectures. Both release payloads
consume the resulting digest. A working tree can check a published runtime
without signing or publishing anything.

Once the runtime is available, run
`t test os-release-rehearsal-aarch64 os-release-rehearsal-x86_64` on the
candidate checkout. These checks use the release payloads and disposable
boot keys. If only the second boot fails, compare the serial logs from
`os-release-seal-{arch}` and `os-release-rehearsal-boot-{arch}` before
changing the base image.

### Publish just the offline runtime

If the registry has no runtime for this fingerprint, the release maintainer
can push an annotated `vos-runtime-YYYY.MM.DD` tag on the reviewed commit.
This publishes the runtime used by both architectures. It does not publish
new RPM snapshots, desktop images or installer downloads.

Before tagging, run the preview and both snapshot checks.

```sh
t test --rev "$(git rev-parse HEAD)" rpm-snapshot-aarch64 rpm-snapshot-x86_64 image-env-runtime-preview
```

Check both snapshot logs for a verified `frozen RPM snapshot` digest. An
unpublished snapshot can pass the preview using local packages. The signer
requires both published digests.

The tag runs `seal-env-runtime`, both native installation checks,
`sign-env-runtime`, `release-env-runtime` and `os-release-runtime`. Verify
the result with `t test --rev <commit> os-release-runtime`. After fixing a
transient failure, a publisher can retry the same release with
`t dispatch os-release-runtime --repo tilo --ref tag:<existing-tag> --publish`.
Use the original tag, which runs the workflow from its own commit.

The runtime fingerprint alone cannot tell you whether an older tag can
publish it. For example, `v0.5.5` compares the two RPM references for
equality. Each architecture now has its own digest. Use a release tag
that verifies each tree against its own signed snapshot.

For a local availability check, `os/dev/resolve-env-runtime.sh --exists`
returns 1 for a missing tag and 3 for a registry lookup failure. It skips
signature and platform checks.

For each of `aarch64` and `x86_64`, t compiles the OS programs and packages
the apps. The release payload includes the signed runtime so a shell can
start offline. The image builder combines that payload with the base system,
packages and kernel for that architecture. A development VM can use a
locally built runtime, so a passing development install can coexist with
a missing release runtime.

## Select the OS before tagging the installer

The live installer and the OS it puts on disk have separate release identities.
With `tools/ci/publish/installer-target.json` set to `null`, only disposable VM
testing is possible. The release catalogue refuses these builds before signing.

1. Use the original protected OS publication run. From the repository
   root, set `RUN` to its run ID and choose a new staging directory.

   ```sh
   python3 -I tools/ci/publish/installer_target.py stage ../installer-selection --run "$RUN"
   ```

   This downloads only the outputs of `publish-os-release` and
   `sign-os-release`. It matches the index and both architectures to the
   release receipts and checks that the statements agree on the source,
   generation and build invocation. It stages the two files together without
   editing the checkout. An existing destination is left alone.

   Review the printed source revision, generation and three digests against
   the published release. Copy `installer-target.json` and
   `installer-target.rekor.json` from the staging directory into
   `tools/ci/publish/` and commit them together. The second file holds the
   public log proofs for the exact provenance envelopes. Staging compares
   metadata. The next step verifies the signatures and proofs. Keep private
   firmware and board-specific images out of this selection.

2. Run `t test medium/target-aarch64 medium/target-x86_64`. Each job verifies
   the index and child signatures, build provenance, generation and revision
   and checks the saved signature and provenance offline with the system's
   Rekor key. A missing signature or a failed fetch
   stops assembly. Both the raw image and USB-free bundle come from the same
   disk with that transport and a sealed copy of its expected identity.
3. To rehearse a candidate before tagging, run these checks together in Bash.
   They share the installer disk and the independent Chromium build for each
   architecture. Unchanged Chromium inputs can reuse a finished build.

   ```bash
   t test medium/cycle-{aarch64,x86_64} medium/internal-cycle-{aarch64,x86_64} \
     release-catalog/imager release/internal-rehearsal-{aarch64,x86_64}
   ```

   The internal cycles export just the USB-free bundle from each verified
   disk through `medium/internal-bundle`. The catalogue already runs
   `release/medium-{arch}` on both architectures. It packages the download
   and bundle with the version from the Imager manifest. Adding
   `medium/imager-{arch}` repeats compression and bundle export for a
   development build. Run that check separately if you need that build.

   These checks publish nothing. For a single screen, start with
   `t test --input screens=destination imager-journey-screenshots` to see
   the live installer's disk and review pages without building an OS image.

   Check encrypted erase, prepared partitions and guided installation beside another OS.
   In the erase cycle, interrupt setup at identity backup. Unlock the disk,
   sign in and check that the backup choice resumes. Choose **Later** and,
   if offered extra media formats, **Not now**. On the welcome screen,
   **Take a tour** walks through four pages. **Continue to desktop** skips
   the tour. The VM exercises the tour and checks the installed desktop.
   Publication of either internal bundle requires both medium cycles and
   both signed Linux USB-free installation cycles. These VM tests do not
   qualify any physical model.
   Verify boot, recovery and device support on each model before listing it.

## Publishing a release

Set the candidate version in `apps/imager/Cargo.toml` and update the matching
package in `Cargo.lock`. From the release checkout, run
`python3 -I tools/ci/imager_preflight.py` before starting the image builds.
It checks the candidate tag on `origin` and compares the installer jobs and
their required dependencies with healthy workers in `t status`. This lookup
doesn’t build anything or publish a tag. Never move an existing release tag.

The public check leaves grants unchecked and returns a nonzero status. A t
operator can do the full check from a reviewed checkout on a trusted host
with access to the server configuration for the same t instance.

```sh
python3 -I tools/ci/imager_preflight.py --server-config-stdin < /path/to/server-config.toml
```

Keep the configuration out of CI and the checkout. The report names missing
[credentials](#credentials), checks the installer tag and repository scope,
and looks for a worker that meets all the job’s signing labels at once.
It cannot validate certificate contents, remote service permissions or the
tools installed on each worker. On Linux, jobs with stored secrets need a
worker that can run a VM. Nested install tests need user namespaces and
access to `/dev/kvm`. The Mac jobs use Apple silicon with Rosetta. The Intel
cask job runs Homebrew itself under Rosetta and checks that it installed
the x86-64 binary for the tagged version.

The [candidate rehearsal](#select-the-os-before-tagging-the-installer)
includes `release-catalog/imager`. To verify just the two media and embedded
USB-free manifests, run `t test release-catalog/imager`. Unsigned jobs read the version from the
manifest. Signing checks require the protected tag to match it exactly.
The OS registry and installer have separate signing and publishing jobs.

Pushing a protected `imager-vMAJOR.MINOR.PATCH` tag runs the same checks on the
tag, then:

1. `sign/linux-{arch}` signs the Linux downloads with the release key and adds
   its public half and fingerprint; `sign/medium-{arch}` signs the installer
   medium with the same key; `sign/windows-{arch}` Authenticode-signs the
   Windows packages; the macOS checks sign and notarize theirs.
2. `release/install/linux-{arch}` installs and starts each signed Linux
   download in a clean guest. `release/windows-x86_64-install` runs the signed
   setup under Wine and compares the installed program with the signed EXE.
   `sign/macos-{arch}` verifies Gatekeeper acceptance and starts the app
   directly from the notarized DMG. Windows ARM64 still needs a native test.
3. `publish-github-release` creates the immutable GitHub release in
   `tilo-os/releases` (`apps/imager/packaging/publish-github-release.sh`), after
   `verify-linux-release.sh` authenticates the Linux trust bundle. It needs every
   release installation check to have passed.
4. `publish-winget`, `publish-homebrew-tap` with the `homebrew-{formula,cask}-{arch}`
   install tests, and `publish-site-downloads` follow it.

The owner decides when to release. To confirm availability after tagging,
check that the GitHub release contains the signed files, then check the
published tag and asset links in `tilo/site` at `src/data/imager-release.json`.
The site update waits for the package manager checks too. The OS generation,
installer tag and public download can advance at different times.

## Credentials

The t server supplies these secrets to trusted checks. Match each check’s
`secrets` in `t.toml` to the server’s configured name, repository, ref and
eligible worker labels. A rule for `tag:v*` does not match `tag:imager-v*`.
Keep credentials out of the repository, worker images and logs.

Use `t follow RUN_ID` to find skipped signing jobs and
`t log --run RUN_ID sign/linux-x86_64` to inspect a specific refusal.
A missing grant can skip a job before a worker starts, even while other
packages are still building.

| Secret | Check | What |
|---|---|---|
| `TILO_CAPTURE_RUNTIME_IDENTITY_KEY`, `TILO_CAPTURE_SERVICE_IDENTITY_KEY`, `TILO_CAPTURE_QUALIFIER_BASE`, `TILO_CAPTURE_SOURCE_ASSETS` | `release/linux-{arch}` | Capture service identities and build inputs |
| `TILO_MAC_SIGNING_P12`, `TILO_MAC_SIGNING_P12_PASSWORD`, `TILO_MAC_EXPECTED_TEAM_ID`, `TILO_MAC_EXPECTED_CERT_SHA256` | `sign/macos-{arch}` | Developer ID certificate and expected signing identity |
| `TILO_APPLE_ID`, `TILO_APPLE_TEAM_ID`, `TILO_APPLE_APP_PASSWORD` | `sign/macos-{arch}` | Apple notarization |
| `TILO_LINUX_SIGNING_KEY_ASC` | `sign/linux-{arch}`, `sign/medium-{arch}` | Linux release signing key |
| `TILO_LINUX_EXPECTED_FINGERPRINT` | `sign/linux-{arch}`, `sign/medium-{arch}`, `publish-github-release`, `publish-site-downloads` | Full fingerprint of the Linux release key |
| `TILO_PACKAGES_TOKEN` | `publish-internal-bundle-{arch}`, `publish-target-policy-{arch}` | `write:package` on `code.tilo.so` for the internal installer and target policy packages |
| `TILO_AUTHENTICODE_CERT_CHAIN`, `TILO_WINDOWS_PUBLISHER` | `sign/windows-{arch}` | with the KMS key t's identity token reaches |
| `GITHUB_RELEASE_TOKEN` | `publish-github-release` | write access to `tilo-os/releases` |
| `WINGET_GITHUB_TOKEN`, `WINGET_GITHUB_USER` | `publish-winget` | the WinGet submission bot and its login |
| `HOMEBREW_TAP_TOKEN` | `publish-homebrew-tap` | `tilo-os/homebrew-tilo` |
| `TILO_SITE_GIT_TOKEN` | `publish-site-downloads` | the site's `imager-release.json` |

## Internal installer bundle

For [USB-free installation](architecture/usb-free-install.md), Imager
uses the manifest embedded for the host architecture to plan disk space
offline. It downloads the two raw images when the user proceeds. The
`release/medium-{arch}` check packages the same verified disk as
`medium/imager-{arch}`, using the candidate version for download URLs and
the internal bundle.

1. **Test** (`export` or `publish`): installs `btrfs-progs`/`dosfstools`/
   `qemu-img`, runs `os/tests/internal_bundle_test.py`,
   `os/tests/internal_bundle_catalog.sh` and, as root,
   `os/tests/internal_bundle_export.sh` against loop devices.
2. **Export** (`export` or `publish`): `os/dev/export-internal-bundle.sh`
   runs `os/dev/internal-bundle.py export` through `sudo -n` on
   `os/output/installer/qcow2/disk.qcow2`. It copies the one live UKI, unchanged
   and still signed, to `/EFI/BOOT/BOOT{X64,AA64}.EFI` (the UKI finds the
   staging root through `root=tilo-auto` and the Tilo staging root partition
   type), reserves the handoff files, shrinks
   the Btrfs root to its minimum plus 1 GiB, and writes
   `tilo-internal-installer-ARCH{.json,-esp.img,-root.img}` plus the catalog
   entry `internal-catalog-ARCH.json`. Candidate builds use
   `imager-vMAJOR.MINOR.PATCH` for `release_id`. Development media use
   `imager-v0.0.0`.
3. **Catalog**. In `release-catalog/imager`, `build-release-catalog.sh`
   checks every entry against the exact manifest bytes beside it, parses the
   manifest with the exporter's own validator, requires the package URL
   from step 4, and with `TILO_REQUIRE_INTERNAL_BUNDLE=1` requires both
   architectures. The entries appear as `CatalogRelease::Internal`
   (`purpose: tilo-internal-installer`, `layout: internal-bundle-v2`). The
   build needs `tilo-installer-catalog-v2.json` and each referenced
   `tilo-internal-installer-ARCH.json` in the same directory. Preserve their
   exact bytes. The build rejects a missing manifest or a digest or size
   mismatch. The GitHub and Forgejo release publishers skip these catalog inputs.
4. **Publish** (tag only): t's `publish-internal-bundle-{arch}` check runs
   `publish-internal-bundle.sh`, which uploads components first and the manifest last to the Forgejo generic package
   `https://code.tilo.so/api/packages/OWNER/generic/tilo-internal-installer/TAG/`,
   then downloads each file anonymously and compares digests. Existing files
   are never replaced; a rerun only verifies them.

   A release that wants source-host TPM preparation also publishes a small
   target policy bundle: `target-policy-catalog-<ARCH>.json` plus the exact
   `tilo-target-policy-<ARCH>.tar` it names. The archive contains only
   `tilo-target.efi` and one `predictions/generation-<N>.json` with its
   `.uki.sig`, all signed by the release authority whose public key is embedded
   in the shipped Imager. t's `target-policy/imager-{arch}` check, dispatched
   with `published_os_image` naming the verified multi-architecture release
   index, resolves the exact child of that index, requires that child's
   `org.opencontainers.image.revision` label to equal the release's source
   commit, verifies its release signature and SLSA provenance, and reads only
   `/boot/tilo-target` from it. `apps/imager/packaging/export-target-policy.py`
   checks the PE architecture and both the target-UKI signature and the
   generation prediction against `keys/tpm2-pcr-signing.public.pem`, then writes
   the deterministic archive and fragment. `publish-target-policy.sh` uploads
   the archive first and the fragment last to the `tilo-target-policy` generic
   package, then downloads both anonymously and compares their digests and
   sizes. t's `publish-target-policy-{arch}` check does this for a dispatch
   that names the published OS image and the release; it reads the package
   token from `TILO_PACKAGES_TOKEN` like the internal bundle's publish, and the
   catalog omits the entry until one is published rather than naming a package
   nobody published. `build-release-catalog.sh`
   verifies the fragment and its archive with the same producer before merging
   the `tilo-target-policy` / `target-policy-bundle-v1` entry. Until such an
   entry is published, the source installer honestly defers destination-bound
   TPM protection instead of treating an arbitrary local bundle as a qualified
   artifact. The GitHub and Forgejo release publishers skip both target-policy
   inputs; they are package bytes, not release downloads.

   To inspect a bundle by hand, or to rehearse without release authority:

   ```sh
   apps/imager/packaging/export-target-policy.py export \
     --image registry.tilo.so/tilo/tilo@sha256:<published-child> \
     --arch x86_64 --release-id imager-vX.Y.Z \
     --expected-source <40-hex-commit> --output dist/tilo-target-policy
   apps/imager/packaging/export-target-policy.py verify \
     --bundle dist/tilo-target-policy --release-id imager-vX.Y.Z
   ```

   `export ... --diagnostic` writes only
   `tilo-target-policy-<ARCH>.diagnostic.tar`; it checks the bundle shape but
   neither signatures nor image authority, and it never writes a catalog
   fragment. A rehearsal can therefore inspect diagnostic bytes without
   populating an empty catalog or passing a release check.

Why a Forgejo package on `code.tilo.so` rather than a release attachment:
the Imager accepts internal manifests from that origin only
(`trusted_catalog_url` in `apps/imager/src/release.rs`); each architecture
publishes independently without racing one draft release; the root image
routinely exceeds GitHub's 2 GiB asset limit; and the multi-GiB images never
travel through workflow artifacts. Configure Forgejo accordingly:

- the package owner is public, so anonymous downloads work;
- package blobs are served by Forgejo itself: the Imager refuses cross-origin
  redirects, so object-storage `SERVE_DIRECT` must stay off for packages;
- `[packages] LIMIT_SIZE_GENERIC` (and any reverse-proxy body limit) admits
  the root image, typically several GiB;
- the `internal-bundle` broker returns a 5–15 minute token with
  `write:package` for that owner only, after the usual protected-tag OIDC
  validation.

On an installer tag, `release/internal-rehearsal-{arch}` first stages that
architecture’s exported bundle with a build of the host installer that embeds
the tag’s catalog. It installs Tilo, boots the retained Fedora system and
checks the space reclaimed on a second Tilo boot. It needs no signing keys.
The Linux packager compares the rehearsal’s `evidence/01-inputs.json` and
`evidence/verdict.json` with the catalog before enabling USB-free setup in
the tarball and AppImage. A failed rehearsal, a different manifest or a
different release stops that package build. Flatpak keeps its removable
drive writer.

Both `release/internal-cycle-x86_64` and `release/internal-cycle-aarch64`
must pass before either internal bundle or the downloads can go live.
Each runs on native hardware with a prepared Fedora guest. It extracts the
executable from that architecture’s signed Linux tarball and stages the exact
bundle queued for publication. In `evidence/04-request-summary.json`,
`guided_install` must be true for the packaged executable and the guest’s
native bundle without a developer override. Each check covers refusal when
another system has scheduled a boot, removal, interruption and resume, and a
full install followed by a cold boot of the retained Fedora system. Compare
`package.sha256` and each scenario’s `evidence/01-inputs.json` with the
candidate tarball, executable and manifest.

To inspect the installer without a disk build, choose a screen set.

| What changed | Command | What to look for |
| --- | --- | --- |
| Hardware report | `t test imager-journey-screenshots --input screens=target` | Import a report for an unavailable target. Scan the guide on another device, then replace the report or enter a different model. |
| Identity and backup | `t test imager-journey-screenshots --input screens=identity` | Follow both choices through sign-in or creation. Check the code field and backup shortcut at 320 pixels with double text size and at laptop width. |
| Space picker | `t test imager-journey-screenshots --input screens=storage` | The maximum should be reachable and the size readable with enlarged text. |
| Disk page after reboot | `t test imager-journey-screenshots --input screens=destination` | In both themes, check which system stays, how the selected space is divided and how to return to the existing system. |
| The whole handoff | `t test imager-journey-screenshots --input screens=compact` | Compare the picker, review and destination. Check that each screen explains the next decision. |

Run `t outputs imager-journey-screenshots --run RUN_ID --to target/preview`
with the run ID printed by t. The destination pictures use a simulated
Windows disk at two window widths. They exercise the live installer's UI.
The Linux boot test below checks that the real handoff reaches that UI.
If it stops at the disk step, compare `evidence/05-disk.json` with the
captured frame and OCR transcript. The console reports the selected disk,
installation method and saved settings even if OCR misreads the screen.

For a full installation, run `t test internal-install-cycle-aarch64` or
`t test internal-install-cycle-x86_64`. These use development media and the
local runtime. They can run before the signed offline runtime is published.
To work on the reboot into the installer, append `--input scenario=round-trip`.
This skips the three staging-only scenarios. Run without that option for
all four. The development VM exposes its install proof port on the boot
that goes from Fedora to the installer. The installed system boots without it.
The prepared Fedora disk is shared with the server install test on x86-64.
Compare each scenario’s `evidence/02-prepared.json` with its
`evidence/01-inputs.json` to identify the original Fedora image and the
prepared disk used as the overlay’s backing file.

For the round trip, compare `evidence/12-check-final.json` (the disk and
firmware as Fedora sees them) with `evidence/13-capacity.json` (bytes in
the partition, LUKS header, mapping and filesystem after a second unlock).
The partition can grow before the filesystem does. Both shutdowns from
Tilo must complete without forcing the VM off.

Use `medium/internal-cycle-x86_64` or `medium/internal-cycle-aarch64` to
rehearse the exported distribution bundle with a test executable and the
prepared Fedora guest. Both run without a development proof port.
Only the tagged check tests the packaged Imager. None of
these VM checks qualifies Windows or a physical ARM device.

The installer still checks the actual computer and the proposed disk
layout before it offers installation. See `os/dev/internal-bundle.py` for
the checks that can run offline during export.

## Kernel buildroot snapshot credentials

The kernel buildroot (`tools/ci/publish/kernel-buildroot.sh`)
is authenticated, signed and pinned like the RPM snapshot and kernel; it
needs no stored secret of its own:

- The builds hold no credentials. Each architecture builds natively and must carry a
  matching `/usr/lib/tilo/kernel-buildroot-arch` marker and base, a recorded package
  list, exactly one signature-checked kernel SRPM and no remaining yum repositories.
- Signing exchanges an OIDC identity token for the KMS signing
  role (`os/dev/configure-cosign-kms.sh`) and signs both digests with a transparency
  log entry; publishing pushes them with a `registry.tilo.so` identity token.
- Pinning takes the published buildroots of a release only when main would build
  the same ones (the inputs digest), verifies both signatures with
  `keys/cosign.pub` and writes `os/kernel-buildroot-snapshot.env` from what the
  release's publish step reported (`kernel-buildroot.sh pins`), committed by hand:
  nothing moves the pins by itself.

Do not configure `COSIGN_PRIVATE_KEY` or `COSIGN_PASSWORD`.

## Package indexes

`publish-homebrew-tap.sh` updates the pre-created `tilo-os/homebrew-tilo`, renders
the formula and cask from release digests and commits them locally. Homebrew
clones that commit and audits both architectures. Only the audited commit can
be pushed to `main` with `HOMEBREW_TAP_TOKEN`.

Run `t test homebrew-rehearsal-aarch64 homebrew-rehearsal-x86_64` before
tagging. These jobs run the pinned Homebrew version against a disposable Git
tap and fixture assets without a publication token. They check the packaging
and audit process. The tag jobs then install the published formula on each
Linux architecture and both casks on Apple silicon (Rosetta required for
Intel). Each job uses a fresh Homebrew checkout. The cask checks verify the
installed executable's architecture and app version before uninstalling.

WinGet's public consumer path is the Microsoft community index. A self-hosted
source is a separate HTTPS REST service that every user must add as
administrator, so Tilo does not make it the default. `publish-winget.sh` creates
the release bot's GitHub fork when needed and opens the one-version PR expected
by `microsoft/winget-pkgs`, with the dedicated bot's `WINGET_GITHUB_TOKEN` and `WINGET_GITHUB_USER` secrets.

t's `imager-winget-acceptance` check runs every six hours and on dispatch
(`t dispatch imager-winget-acceptance`). It reads the release already published by
the landing page, refuses to select another version, keeps that release's download
root and signing fingerprint, and advances `submitted` to `available` only after
Microsoft's public index serves the exact identifier and version. It pushes the
site with a token of the website bot that may push the site repository: the
server config gives the check it as `TILO_SITE_TOKEN`, and the check fails when
it is missing.

After publication, add the Tilo tap with
`brew tap tilo/tilo https://github.com/tilo-os/homebrew-tilo.git`.
Trust only the package you intend to install.

| System | Trust the package | Install |
| --- | --- | --- |
| Linux | `brew trust --formula tilo/tilo/tilo-imager` | `brew install --formula tilo/tilo/tilo-imager` |
| macOS 13 or later | `brew trust --cask tilo/tilo/tilo-imager` | `brew install --cask tilo/tilo/tilo-imager` |

On Windows, run `winget install Tilo.Imager` after the community index lists it.
