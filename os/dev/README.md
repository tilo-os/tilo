# Tilo headless VM dev toolkit (`os/dev/`)

Build the Tilo bootc image and boot it in a headless QEMU VM to inspect bootup,
capture screenshots, drive the greeter, and pull logs — no physical display, no
GUI. Built for the reference dev box (immutable Fedora/Bazzite host, build deps
in a distrobox), but configurable for any host via env vars.

```
os/dev/
  _common.sh       shared config + helpers (override via env); tilo_vm runs
                   `tilo-vm qemu`, which builds every QEMU command line
  build-image.sh   os/image/compile.sh in the OS builder -> podman build -> disk-image.sh -> qcow2
  disk-image.sh    container image -> bootable qcow2 (systemd-repart + bootc install)
  vm.sh            boot / login / screenshot / logs / stop (boots through
                   `tilo-vm qemu boot`; TILO_VM_BIN names a built tilo-vm,
                   otherwise this checkout's is built on first use)
```

For changes to the development login, run `t test os-disk-user` first.
It creates the account inside a disposable VM and checks the SELinux
labels on the installed account files and home. Run `t test suite-os` for
the disk builder's credential handling. The graphical installer creates
its account on first boot through a separate path.

## Prerequisites

The host is assumed immutable, so qemu and friends live in a **distrobox**
(default name `my-distrobox`). Install once:

```bash
distrobox enter my-distrobox -- sudo dnf install -y \
    qemu-system-x86 qemu-img edk2-ovmf virglrenderer socat ImageMagick
```

Note that `qemu-img` may resolve to an Android SDK copy earlier on `$PATH`;
`disk-image.sh` calls `/usr/bin/qemu-img` by path for that reason.

Host needs: rootless `podman`, **passwordless `sudo`** (for the loopback mounts
`disk-image.sh` needs and for offline journal extraction), `/dev/kvm`, and a GPU
render node under `/dev/dri` (a Mesa iGPU is strongly preferred for GL — see
gotchas).

If your host has qemu + tools natively, set `TILO_DISTROBOX=""` to skip the box.

## Quick start

```bash
# 1. Build the image (≈ a few min incremental; first cargo build is long).
TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY=<published-64-hex-owner-key> ./os/dev/build-image.sh

# …or skip the Browser and its Chromium engine runtime. The boot chain is
# untouched, so this is the build to use when the question is "does it boot?".
TILO_WITH_BROWSER=0 TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY=<published-64-hex-owner-key> ./os/dev/build-image.sh

# …or don't build at all. The image builds in CI here, so the local half of
# the pipeline is often just the disk step: pull what CI published and image
# that. Anyone may pull from registry.tilo.so; no login.
podman pull registry.tilo.so/tilo/tilo:<tag>
podman tag  registry.tilo.so/tilo/tilo:<tag> localhost/tilo:latest
TILO_SKIP_BUILD=1 ./os/dev/build-image.sh

# 2. Boot + greeter + login + desktop, screenshots into a dir:
./os/dev/vm.sh capture-boot ./vm-artifacts

# …or drive it step by step:
./os/dev/vm.sh boot --gl                # GL so the DRM compositor can render
./os/dev/vm.sh wait                     # block until the greeter accepts input
./os/dev/vm.sh login --passcode-only    # one-account disk: types the passcode (tilo)
./os/dev/vm.sh login                    # two-field form: types tester / tilo
./os/dev/vm.sh shot desktop             # -> /tmp/tilo-vm/desktop.png
./os/dev/vm.sh serial 'greetd|shell|panic'   # grep the boot console
./os/dev/vm.sh stop
```

Login: **`tester` / `tilo`** (from `os/config.toml`).

## Display modes

QEMU's `screendump` can only read the surface its display backend exposes. There
is **no single headless mode that captures both the 2D greeter and the GL
compositor**, so pick per task:

| Mode | qemu flags | `screendump` captures | Compositor (`shell`) |
|------|-----------|----------------------|----------------------|
| `--2d` (default) | `-device virtio-vga -display none` | GRUB, kernel console, greeter, **and the desktop** | llvmpipe — slow, but it runs |
| `--gl` | `-device virtio-vga-gl -display egl-headless,rendernode=<iGPU>` | **GL compositor scanout** (2D content → "no surface") | hardware GL via virgl |

`vm.sh serial` works in both (the image boots with `console=ttyS0` on x86 and
`console=ttyAMA0` on ARM).

* **`--2d` reaches the desktop.** `/usr/bin/tilo-session --backend drm` paints the
  full desktop through llvmpipe, slowly. `--2d` captures a whole boot — firmware,
  bootloader, console, greeter, login and desktop — in one continuous take, and
  it is what `record-boot.py` defaults to.
* **Graphical greeter.** greetd runs `cage -s -- tilo-greeter` on vt1
  (`/etc/greetd/config.toml`), a graphical Wayland session with a two-field
  form. Return on the username submits, so anything driving it wants Tab
  between the fields.

`--gl` additionally needs `qemu-ui-egl-headless` installed in the VM
environment; without it qemu exits with `Display 'egl-headless' is not
available`. On the reference machine qemu 10.1.5 then **segfaults** in
`hw-display-virtio-vga-gl.so` at startup, so GL headless is currently
unavailable there — which costs nothing for boot capture, given the row above.

## Recording a boot as video

Record a boot with:

```bash
./os/dev/record-boot.py --login --after-login 8 --out boot.mp4
```

The recording preserves capture timestamps. `--login` enters credentials when
greetd is ready. Under `--mode gl`, framebuffer capture is unavailable until
the compositor starts; the script reports the missing frames and time range.

## Testing the boot chain (TPM, encryption, Secure Boot)

```bash
distrobox enter my-distrobox -- sudo dnf install -y swtpm swtpm-tools \
```

| Flag | Effect |
|------|--------|
| `--tpm` | software TPM 2.0 via swtpm, **started** (`--flags not-need-init,startup-clear`); state persists in `$TILO_TPM_DIR`, so a disk enrolled in one boot unlocks in the next |
| `--secboot` | keep the variable store across boots, so keys enrolled in the guest survive a restart of qemu |
| `--attach PATH[,format=raw]` | a second virtio disk (`/dev/vdb`): a blank qcow2 created if missing, or an existing raw file (a tar archive, say) attached as the disk itself — lets a booted image install onto a fresh disk without building the installer medium |

For a reproducible installer-to-target cycle, give the run a unique, portable
name and initialize it once:

```bash
export TILO_VM_CYCLE="release-${CI_RUN_ID:-local}-x86_64"
./os/dev/vm.sh init-cycle
./os/dev/vm.sh boot-installer --no-tpm
# After installation and power-off, retain the same environment:
./os/dev/vm.sh boot-target --no-tpm
```

`init-cycle` removes only that validated cycle's mutable overlay, target, TPM,
runtime and firmware state. Subsequent boots with the same name preserve them,
while the release-medium qcow2 remains read-only behind its overlay. A named
cycle also keeps the OVMF variable store across the installer-to-target reboot.

The same commands run natively on ARM64. `TILO_VM_ARCH` defaults to the normalized
runner architecture (`x86_64` or `aarch64`); set it only for a deliberate TCG
cross-architecture diagnostic. ARM uses `qemu-system-aarch64 -machine
virt,gic-version=max`, AAVMF/QEMU_EFI pflash, `virtio-gpu-pci`, and an explicit
xHCI tablet. Install `edk2-aarch64` on Fedora or `qemu-efi-aarch64` on
Debian/Ubuntu. `--tpm` attaches swtpm as `tpm-tis-device` on the virt machine.
That covers what is not PCR-bound, such as the TPM-and-secret sign-in wrapper.
No AAVMF build is taken to measure, so ARM proves nothing PCR-bound and still
rejects Secure Boot key-store selection until one exact measured AAVMF build
and its PCR behavior have a release proof.

Protected `imager-v*` release jobs additionally run the x86-64 graphical cycle
with `--software-tpm`. The job exports only the public certificate from the
short-lived release signer, verifies its protected fingerprint, and uses
`virt-fw-vars` to create a disposable enforcing OVMF store which trusts that
exact certificate. The installed target must then cold-boot and unlock with the
configured short PIN. Manual rehearsals have no signing lease and therefore do
not claim this proof. This check intentionally does not run on ARM64 until a
specific measured AAVMF build and stable PCR behavior have been qualified.

### Firmware: only the 4 MB OVMF build can measure

Fedora ships two. `OVMF_CODE_4M.secboot.qcow2` has TPM support compiled in;
`OVMF_CODE.secboot.fd` (2 MB) does not, and its TCG2 reports **zero active PCR
banks** — every PCR reads zero, no event log appears, and the TPM is never
started, which is indistinguishable from a UKI that failed to measure. So the
4 MB build is selected unconditionally, and `--tpm` against a host that only has
the 2 MB one is **refused** rather than run. `vm.sh firmware [--tpm] [--secboot]`
prints the selection, including whether it can measure (`tilo-vm qemu firmware`
does the selecting, for every VM launcher in the repository).

Secure Boot *enforcement* is not a qemu flag — it is whether the variable store
carries keys. `TILO_SECBOOT_KEYS` picks the store:

| Value | Store |
|-------|-------|
| `none` (default) | `OVMF_VARS_4M.qcow2` — no keys, setup mode. Measures into PCR 7, accepts an owner-signed UKI; re-seeded on ad-hoc boots and persisted within a named VM cycle |
| `persist` (`--secboot`) | the same pristine store, kept across boots so an enrolment in the guest sticks |
| `microsoft` | `OVMF_VARS_4M.secboot.qcow2` — Microsoft's KEK/db. **Rejects owner-signed images**, so nothing boots; for testing vendor-key enforcement on purpose |
| *path* | a prepared store |

Enrolling owner keys is a deliberate step, never something the template arrives
with: boot with `--secboot`, run `/usr/libexec/tilo-secureboot enroll` in the
guest, reboot the guest.

Use one TPM state dir per scenario (`TILO_TPM_DIR=…`) or a second run unseals
against the first run's TPM.

See `docs/security/boot-chain.md` for what these are for.

Two drivers automate the scenarios end to end. Both drive the guest's own
`/usr/libexec/` tooling, so what they exercise is the shipped path rather than a
re-implementation of it, and both need `sshpass` on the host.

```bash
# encrypted install + boot the result. --passphrase types the secret at the
# LUKS prompt, which is the proof that early userspace opened the root.
./os/dev/test-encrypted-install.sh tpm      os/output/qcow2/disk.qcow2
./os/dev/test-encrypted-install.sh no-tpm   os/output/qcow2/disk.qcow2 \
    --no-tpm --passphrase hunter2
# reproduce the pre-initramfs state on a real boot: same install, initrd line
# removed from the boot entry.
./os/dev/test-encrypted-install.sh noinitrd os/output/qcow2/disk.qcow2 --no-initrd

# generate keys, sign, check enrolment refuses unsigned, enrol, reboot enforcing
./os/dev/test-secureboot.sh os/output/qcow2/disk.qcow2
```

## Extracting logs

1. **Serial console** (`vm.sh serial [grep]`) — always available; captures the
   kernel + systemd boot and anything a unit routes to the console.
2. **App/service errors → console**: add to the unit and rebuild —
   ```ini
   Environment=RUST_BACKTRACE=1
   StandardError=journal+console
   ```
   This is exactly how the compositor's startup panic was first captured.
3. **Offline journal** (`vm.sh journal [grep]`) — stop the VM; it copies the
   disk raw, attaches it read-only on a loop device, unlocks an encrypted root
   with `TILO_PASS`, and runs `journalctl -D` on the guest's persistent journal
   (`/var/log/journal`). Needs root or passwordless sudo, no image changes.

## Operational notes

- **Image base = `fedora-bootc:44`.** F42 is EOL. Binaries are built in a
  Fedora 43 toolbox (glibc 2.42) and run on F44 (newer glibc) — forward-compatible.
  Keep the image base ≥ the toolbox's Fedora release. (Our binaries only need
  GLIBC ≤ 2.39 anyway.)
- **Browser.** The desktop image includes the Chromium engine runtime by
  default. Keep it enabled for the install cycle, which opens a local page
  and verifies the rendered text.
- **AF_UNIX socket path ≤ 108 bytes.** The monitor socket lives at
  `/tmp/tilo-vm/mon.sock`; don't relocate `TILO_RUN` somewhere deep.
- **Use the AMD/Intel iGPU for GL, not NVIDIA.** virglrenderer + NVIDIA's EGL is
  unreliable; `tilo-vm qemu` skips render nodes of vendor `0x10de`. Override with `TILO_RENDERNODE`.
- **Compositor backend.** `shell` defaults to the **winit** backend (nested —
  needs a parent Wayland/X display) and panics on a bare TTY. The Wayland-session
  `.desktop` entries launch it with **`--backend drm`** (smithay libseat + udev +
  DRM/KMS) so it can be the display server on real hardware / in the VM.

## Installer (self-install)

The [OS build](../../docs/release-pipeline.md#how-a-source-change-reaches-a-disk)
produces a bootable image for each architecture. The live qcow2 disk runs
[tilo-installer](../../apps/imager/Cargo.toml) under Cage. It copies the
image it booted from to the target disk, so installation works offline.

For changes to screen detection, run the installer scripts against simulated
guest frames first. This checks when the test can type a secret, how it handles
a failed view, and which screen it expects after reboot. It needs no OS image,
Rust build or KVM worker.

```sh
t test medium/screens
```

For a desktop issue, start with a headless session. It reuses the session
build and skips disk assembly and installation.

- `t test app-walk/apps/browser --test open --test local-page` types the app
  name one letter at a time, checks the full query and first result,
  opens Browser, answers the permission prompt
  and checks the contents of a locally served page.
- `t test app-walk/apps/terminal` checks keyboard input and shell output.

For installer layout changes, run
`t test imager-journey-screenshots --input screens=compact`. It checks the controls
and renders six guided pages at 480×800 in light, dark and high contrast
without building an OS disk. Retrieve that run’s PNGs with
`t outputs imager-journey-screenshots --run RUN_ID --to /tmp/installer-shots`.
Omit the input for the full journey and scaling checks.

For a workspace change that should reach another computer, start with
`t cargo test --locked -p tilo-runtime --lib a_joined_device_can_reply_with_a_record_of_its_own`.
Two local runtimes pair with a ticket. Each creates a record through the
store and reads the title created by the other. This exercises both directions
without an OS build. The test summary measures the exchange and setup.
The full run time also includes compiling the runtime and its dependencies.

For installation and boot, choose the smallest check that exercises the
change. Replace `aarch64` with `x86_64` for an Intel or AMD guest. Each
check runs on a native KVM worker.

| What changed | Command | What runs |
| --- | --- | --- |
| VM host, tools or profile overlay | `t test medium/preflight-aarch64` | Check the worker and fixtures without building the OS |
| Pairing or returning to a workspace | `t test os-acceptance-lean-aarch64 --input tracks=devices` | Issue a code in Settings, sign in on a second VM, exchange notes both ways and verify a typed note saves |
| First call in a new workspace | `t test os-acceptance-lean-aarch64 --input tracks=call` | Finish first use, start a call from search and check that Chat offers Leave call |
| Desktop CLI and workspace actions | `t test os-acceptance-lean-aarch64 --input tracks=admin` | Sign in, finish setup, open Notes, create and find a note, then close Notes |
| Editing and saving | `t test os-acceptance-lean-aarch64 --input tracks=notes` | Type and save text, nest a paragraph and paste a picture in Notes |
| History and startup | `t test os-acceptance-lean-aarch64 --input tracks=history` | Reopen a long note, inspect its history and measure startup |
| Keyboard and touch | `t test os-acceptance-lean-aarch64 --input tracks=input` | Hot-plug a keyboard, type by touch, lock and unlock |
| Browser | `t test os-acceptance-lean-aarch64 --input tracks=browser` | Open Browser, type a local URL and verify the guest served the page and Browser displayed its title |
| App updates and Store | `t test os-acceptance-lean-aarch64 --input tracks=updates` | Update and roll back Notes, check runtime compatibility and run the management commands’ help in Terminal |
| Store across launches | `t test os-acceptance-lean-aarch64 --input tracks=store` | Update and roll back Notes, then find, install and remove a Flathub app in the same session |
| Flathub | `t test os-acceptance-lean-aarch64 --input tracks=flatpak` | Review processor compatibility, install and open an app, then uninstall it and check its data |
| Installed desktop | `t test os-acceptance-lean-aarch64 --input tracks=desktop` | Check the boot entries and run the desktop journeys in one session, including the browser, App Store and Flatpak |
| Installer, encryption or first login | `t test installer-cycle-aarch64` | Install the development image onto an empty virtual disk, cold boot, unlock and check the desktop |
| Distribution disk or partition handling | `t test medium/cycle-aarch64` | Exercise erase, prepared alongside and guided alongside on the release medium |

To compare a focused run with the full desktop on the same commit, use
`--rev <commit>` on both commands. Each track boots a fresh guest. With the
same [image inputs](../../docs/release-pipeline.md#how-a-source-change-reaches-a-disk),
`t` can reuse the installed disk. Run the desktop track when a failure depends
on which windows were opened earlier in the session.

The updates track uses a signed registry inside the guest. The development
image has its own trust root, so this check cannot verify the public catalogue.
The track restores the workspace’s repository settings before it stops the
temporary server.

The single install (`installer-cycle-aarch64`) reuses the development OS build without release LTO.
For screenshots and logs from that exact run, use
`t outputs --run RUN_ID installer-cycle-aarch64` and look under
`target/installer-cycle/aarch64/`. The development disk is unsigned.
After login, `recovery-entry.txt` records whether the boot loader offers
the sealed repair image and defaults to the normal deployment. This checks
the menu and boot policy without starting repair mode. The development
desktop VM uses an unsealed disk and cannot provide that evidence.
Release qualification still requires both architectures and all three modes.

Read `cycle-timing.txt` for time inside the VM cycle. The run duration in
`t` also includes queueing, compilation and disk assembly. If the client
disconnects, use `t follow RUN_ID` to reconnect. For an unexpected rebuild,
`t why-miss --run RUN_ID --check dev-installer-medium-aarch64` compares
the inputs with the closest cached build.

After setup, the [early sign-in screen](../../docs/security/sign-in.md)
can ask for the account password before the encrypted volume opens. A closed
guest console at this point is expected. Compare `19-reboot-greeter.png`
with `20-reboot-desktop.png` and check the hostname in `20-reboot-login.txt`.
The normal session greeter, when present, reports keyboard focus over its
console. A screenshot alone cannot confirm that sign-in succeeded.

For Windows ARM64 development, `t test dev-installer-medium-aarch64` builds the
ARM64 installer medium from the OS image of the same commit, and `t outputs
dev-installer-medium-aarch64` writes it out; it does not rebuild or sign the OS.
Set `TILO_INSTALLER_ROOTFS=ext4` to build an ext4 live root, which WHPX needs
where Btrfs fs-verity reads fail. Uncompress the qcow2 once, then run `tilo
device scenario install --medium <qcow2> --graphics software` on the Windows
WHPX host. Keep the medium as the immutable base for later throwaway install
overlays. Component changes in a running dev VM use `tilo device vm deploy`;
normal OS image changes use `tilo device vm upgrade`. When building a
disposable medium by hand in WSL instead, set
`TILO_PODMAN_BUILD_NETWORK=host` only if Podman's private build namespace
cannot reach the package mirrors while the WSL host can.
Keep `TILO_INSTALLER_OUTPUT` on WSL's native ext4 filesystem during the
build; the raw disk can allocate its full logical size on `/mnt/c`. Export
only the finished qcow2 or its compressed form to Windows.
For a running WHPX installer, `installer-console.py --socket
tcp://127.0.0.1:<console-port> state` reads the same action protocol that the
scenario driver uses.

Alongside installs on a Windows disk have two ESPs. Stock bootc can choose the
first ESP instead of the one mounted under the new Tilo root. The live installer
therefore builds a pinned, installer-only bootc helper that verifies and uses
the mounted ESP; `tilo-install` checks for it before guided partition creation.
The helper is absent from the installed OS image. t's `medium/imager-{arch}` check
builds the medium from this tree's release image, so the installer code and the
OS it installs are one source; an offline medium's preloaded target is checked
against the same pinned OS release.

A CI install medium can instead carry a separately signed generic or Lenovo
ARM64 target in
`/var/lib/tilo-installer/target-oci/`. Before changing a disk, the guest
checks its exact OCI manifest digest, offline Cosign signature, and CI SLSA
provenance with the immutable Tilo public key. It imports only that target
from the local OCI layout, checks the target image's bound update origin, and
installs from the imported image ID. An invalid or partial target stops the
install; it never falls back to copying the live medium. VM proof v2 records
the booted medium and installed target identities separately. The existing
self-install path remains the development default when no offline target is
present.

How it works:

- `Containerfile.installer` bakes the kernel arg **`tilo.install`**. That single
  flag drives everything: `tilo-session-select` launches the installer (not the
  greeter), the `tilo-install` backend refuses to run without it, and
  `tilo-installer-setup.service` (which drops in the passwordless sudoers rule)
  only fires on the live medium. The **installed** system has no such arg, so it
  boots straight to the desktop.
- The backend (`/usr/libexec/tilo-install`) does: `tilo-disk-encrypt prepare`
  → `bootc install to-filesystem --source-booted --target-imgref
  "$TILO_TARGET_IMGREF"`, which copies the booted image out of the medium's own
  composefs repository into the target's as it is stored → writes `name:hash`
  (password via the pure-Rust `tilo-crypto`) into the deployment's writable
  `/etc/tilo/install-user.conf`.
- On the installed system's first boot, `tilo-firstboot-user.service` creates the
  account from that file (`useradd -p <sha512-crypt-hash> -G wheel`) and shreds it. The
  installer then launches that account once into OOBE; after greetd consumes that
  first-session handoff, it restores the normal password greeter for every later
  login and reboot.

```bash
# 1. Build + load the desktop image (the installer is FROM localhost/tilo).
./os/dev/build-image.sh

# 2. Build the installer qcow2 (-> os/output/installer/qcow2/disk.qcow2).
./os/dev/build-custom-installer.sh
#    …or test the OS plumbing without the real UI:
./os/dev/build-custom-installer.sh --stub-ui
# VM size experiment: use a fixed 40 GiB ext4 live root. The builder rejects
# images whose 2x OCI size plus 4 GiB slack would exceed it. Physical use
# requires end-to-end VM peak usage and boot checks for this filesystem.
TILO_INSTALLER_OUTPUT="$PWD/os/output/installer-compact-vm" \
  ./os/dev/build-custom-installer.sh --compact-ext4
#    A local diagnostic image may explicitly add SSH + a wheel account:
TILO_INSTALLER_DEV_PASSWORD='use-a-unique-local-secret' \
  ./os/dev/build-custom-installer.sh --dev-login

# 3. Boot the installer with a blank target disk attached as /dev/vdb.
./os/dev/vm.sh boot-installer --gl     # GL so the installer UI can render
./os/dev/vm.sh wait                    # block until the installer answers its console
#    (drive the UI: pick /dev/vdb, set user/pass, install)

# 4. Stop, then boot the installed result.
./os/dev/vm.sh stop
./os/dev/vm.sh boot-target --gl        # boots $TILO_RUN/target.qcow2
```

Release installer media contain no login account and mask `sshd`; joining a
network must not expose a repository-known maintenance credential. The
explicit `--dev-login` build is for isolated local diagnostics only.

To prove the SELinux handoff in a disposable VM, build a diagnostic medium
from the same source and run the full graphical installer/first-boot cycle:

```bash
export TILO_INSTALLER_OUTPUT="$PWD/os/output/installer-selinux-proof"
export TILO_INSTALLER_DEV_PASSWORD="$(python3 -c 'import secrets; print(secrets.token_urlsafe(24))')"
./os/dev/build-custom-installer.sh --dev-login
./os/dev/test-installer-cycle.sh \
  "$TILO_INSTALLER_OUTPUT/qcow2/disk.qcow2" \
  --build-profile-encoder --selinux-audit-ssh \
  --out "$PWD/os/output/installer-selinux-proof-result"
unset TILO_INSTALLER_DEV_PASSWORD
```

`--selinux-audit-ssh` requires `sshpass` on the VM host and `auditctl` and
`ausearch` in the guest. Guest inspection runs through
`os/dev/installer-selinux-audit.sh` so the release-check cycle script stays free
of guest-shell channels. It fails unless the installer is enforcing, its
live-only policy is loaded, kernel audit is enabled with zero lost records,
and both audit records and the system journal contain no AVC or USER_AVC. The
existing cycle then proves the Finish screen, encrypted target boot, first
login, and a second cold boot. The diagnostic medium adds SSH and a temporary
wheel account, so this result complements the release workflow's graphical
cycle on the SSH-disabled published medium; it does not replace that check.

The installed system's update origin defaults to
`registry.tilo.so/tilo/tilo:latest`. `TILO_TARGET_IMGREF` may select a tag or
digest in a signature-required Tilo repository (`registry.tilo.so/tilo/tilo`,
`registry.tilo.so/tilo/tilo-host` for a server, or `code.tilo.so/tilo/tilo` for
board images); the backend rejects other origins.

### Separate development target on Windows ARM64

A disposable medium can reuse a generic ARM64 CI dev image for the live UI and
install a separate Lenovo dev image. Both images must name the same source
revision. Prepare that transport with
`python3 os/dev/prepare-dev-installer-target.py --help`, then set
`TILO_INSTALLER_OFFLINE_TARGET_DIR`, `TILO_INSTALLER_DEV_TARGET=1`, and
`TILO_UNVERIFIED_VM_INSTALL=1` when building the installer. Normal transports
continue to require signed release targets. The unsigned path requires a dev
live image, the explicit VM marker, a VM proof port, and detected virtualization;
the target must be a dev build (/usr/lib/tilo/image-build) with OpenSSH. A separate target may
provide the installed-target bundle, a sealed board UKI, or one split kernel
and initramfs. For the latter two forms, the installer projects an unsigned
installed UKI from the exact selected CI kernel, initramfs and pinned hardware
DTB. The live medium carries no UKI constructor: for a split kernel,
`prepare-dev-installer-target.py --rpms-ref` builds the UKI on the runner with
the boot adapter's `uki-tools` stage and ships it beside the OCI layout as
`target-uki.efi`; the installer checks its kernel, initramfs and DTB against the
selected image and writes only the installed command line into the space
reserved for it. It verifies the installed OCI manifest, origin, composefs and
bootc payload digest before adding the TILO_BOOT mount. A sealed target retains its original
origin and loader entry; a split target changes only its boot representation.
No OS rebuild, image commit or registry upload is involved. The signed release
promotion path continues to require its prebuilt target bundle.

Run the medium through `tilo device scenario install` on Windows ARM64.
The Windows backend requires WHPX and never falls back to TCG. A selected dev
target emits proof v4: target manifest, source/run locators, deployment origin,
composefs, UKI hash and GPT identities. This is VM evidence, not a CI signature:
a physical copy requires signed release evidence, which the Windows-direct
receipt guard checks. A Lenovo board install can use `--skip-target-boot`
because its hardware UKI cannot boot QEMU's generic machine; the generic
scenario must cover full encrypted boot and the board source still requires an
independent boot-file/root audit before physical use. All physical identity,
source extent, EFI file and full readback checks still apply. The final copy
leaves C: untouched, so its pagefile can remain active; partition shrinking
retains the pagefile restriction.

To reinstall into an owned Windows raw VM source, stop its VM and run
`prepare-windows-direct-source.py reset-template --plan PLAN --manifest MANIFEST
--source-raw RAW --confirm-source-disk-guid GUID`. Use the original template
manifest and its disk GUID. The command validates the reviewed geometry and
synthetic Windows preservation samples, acquires an exclusive Windows file
handle, clears the first and last MiB of each reviewed disposable Tilo extent
to invalidate old filesystem headers, then restores the template GPT. Bulk
payload bytes and allocated blocks remain for overwrite by the next install,
avoiding a second large target. Synthetic Windows payload bytes stay unchanged.
Previous installation proofs become obsolete for this source. This command is
for file-backed VM sources only; it never opens a physical drive.

## Configuration (env vars)

`TILO_DISTROBOX` `TILO_IMAGE` `TILO_OUTPUT` `TILO_DISK` `TILO_RUN`
`TILO_VM_CYCLE` `TILO_RENDERNODE` `TILO_USER` `TILO_PASS` `TILO_MEM` `TILO_SMP` — see `_common.sh`.
Custom installer: `TILO_INSTALLER_IMAGE` `TILO_INSTALLER_OUTPUT`
`TILO_INSTALLER_DISK` `TILO_TARGET_DISK` `TILO_TARGET_SIZE` `TILO_TARGET_IMGREF`.
`TILO_INSTALLER_DEV_PASSWORD` is required only with `--dev-login`.
PCR signing runs only when `TILO_REQUIRE_PCR_PREDICTION=1` (release CI) or the
developer explicitly sets `TILO_ALLOW_LOCAL_PCR_SIGNING=1`; exporting a signer
path alone never invokes it. `use-published-image.sh` verifies a digest-pinned
Tilo release and its provenance, loads it as `TILO_IMAGE`, and prints its verified
embedded generation for installer-media builds.
Disk image: `TILO_RETAINED_GENERATIONS`.
