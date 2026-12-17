# Security & identity defects — as-built audit, 2026-07-30

Findings from a four-way survey of the boot chain, identity/key management, threat-model
documentation, and the cryptographic-roles implementation. This file preserves **defects
observed at the original audit snapshot**; later status notes distinguish repaired source
from still-open validation. The forward-looking design lives in
`docs/security/architecture.md` and deliberately does not
reference any of this.

Severity: **P0** = exploitable or silently produces invalid security state. **P1** = a documented
guarantee is not delivered. **P2** = correctness/hygiene.

Findings that have since been fixed carry a **Resolved** note naming the test that holds the fix
in place. The description of the defect is left as it was written, so the record still says what
was wrong: file:line citations in a description are as found, and the current source is named in
the status note below it.

Statuses, current paths and regression-test names were last reconciled against source on
2026-12-03 for P1-8, P1-10, P2-3b, P2-3c, P2-7, P2-8 and P2-9, on 2026-12-04 for P1-3, P1-4,
P1-6, P1-12, P2-1, P2-2, P2-4, P2-5 and P2-6 (where a named test was run then, the status note
says so) and for the cryptographic entries P1-14 and P2-11; the rest were last reconciled on
2026-10-14. No pass ran an installed, booted or deployed qualification, and a status note never
claims one unless it names the receipt.

---

## P0-1 — The identity ceremony persists a key that cannot sign

`crates/ui/ui-core/src/widget/identity_flow/mod.rs:180-191`

`SerializableIdentity::from_identity` cannot reach into `frost_ed25519`'s `SigningKey`, so it
persists `SHA-512("tilo-identity-flow-v1-placeholder-key" ‖ group_public_key)` as `secret_bytes`.
The in-source comment says it outright: *"clearly NOT useful for signing."*

Any identity minted through the UI ceremony produces signatures that do not verify against its own
recorded public key.

Compounding: `crates/core/tilo-identity/src/store/unix.rs` detects the pubkey/secret
mismatch and **deliberately does not fail** — the only signal is a
`#[cfg(debug_assertions)] eprintln!`. In a release build the failure is silent.

`crates/desktop/session/src/mount/firstboot.rs:190-226` correctly bypasses this path and writes the real dalek seed via
`ThresholdIdentity::bootstrap_single_device_seed`. So firstboot-minted identities are valid and
ceremony-minted identities are not, with the same on-disk format and no way to tell them apart.

**Fix direction:** add the key-extraction helper to `threshold-identity`, delete the placeholder
branch, and make the mismatch fatal in the identity store rather than advisory.

**Resolved.** A person's root is a plain ed25519 key; the identity store persists its seed, and
its record loader refuses a record whose secret does not derive its recorded public key, in every
build profile. Every writer goes through one encoder (`IdentityRecord::from_root` in
`crates/core/tilo-identity/src/store/unix.rs`). Held by
`crates/core/tilo-identity/src/store/unix.rs::tests::a_minted_identity_round_trips_and_signs_for_itself`
(phase `the_recorded_secret_signs_for_the_recorded_public_key`) and
`crates/core/tilo-identity/src/store/unix.rs::tests::a_local_secret_must_derive_the_recorded_key_to_sign`
(phase `secret_that_does_not_derive_the_recorded_pubkey_is_refused`).

---

## P0-2 — The FUSE replication path performs no authentication

`crates/core/fs/src/sync.rs:159-195`

`SyncProtocol::accept` takes any connection on `TILO_FS_SYNC_ALPN` and:

- `MODE_FULL` → serialises the entire namespace document to the caller (`sync.rs:169-171`)
- `MODE_SYNC` → feeds inbound bytes directly into `sync_receive` (`sync.rs:179-183`)

There is no identity check, no ACL consultation, and no signature verification on either branch.
The same applies to `fetch_remote_doc` (`sync.rs:104-113`) and the anti-entropy full-document merge
(`sync.rs:317`).

The ACL in `crates/core/fs/src/acl.rs` is well-built — fail-closed, deny-biased, delegating to
`collab_types::decide_capability`, and it aborts the mount rather than serving unenforced. But it is
consulted only on the FUSE syscall path (`crates/core/fs/src/fs.rs:432`, `:456`, `:561`), i.e. against local
processes. **It is not a replication boundary.**

Any peer that can reach the endpoint and speak the ALPN can read and rewrite the whole namespace.

**Fix direction:** the responder must resolve the connecting node to an identity and evaluate the
ACL per-connection. Depends on a real, persistent device identity existing first.

**Resolved in source; runtime qualification separate.** At
[Tilo `260d8c7d3f`](https://code.tilo.so/tilo/tilo/commit/260d8c7d3f7133c36bf8a7d97a87fb264c286926),
[`SyncProtocol::accept`](../../crates/core/fs/src/sync.rs) calls
`authenticate_connection` before request dispatch. `serve_request` refuses a different
workspace and requires whole-workspace read authority for a document or write authority
for sync. `accept_namespace_payload` checks authority and the workspace/device signature
before applying bytes; sync rounds recheck the live write authority. The historical
unauthenticated replication description above is not a current-source vulnerability claim.

Existing regression sources are
[`peer_auth::tests`](../../crates/core/fs/src/peer_auth/tests.rs)::
`peer_auth_rejects_tampered_expired_future_or_revoked_certificates` and
[`sync::tests`](../../crates/core/fs/src/sync/tests.rs)::
`namespace_documents_reach_only_entitled_peers_and_readers_cannot_author`,
`a_host_refuses_a_namespace_request_for_another_workspace`, and
`a_sync_message_of_another_workspace_is_refused_and_nothing_merges`.
These names and guards were checked against source for the documentation correction;
no tests or installed/deployed acceptance were run by that check.

---

## P0-3 — The iroh node key is ephemeral, so FS attribution and ACL subject rotate every boot

`crates/core/fs/src/sync.rs:89-96` builds the endpoint without ever passing a `secret_key`, so the iroh NodeId
is freshly random on every process start.

Consequences:

- `crates/core/fs/src/main.rs:221,286` sets `author = endpoint.id().to_string()` — authorship attribution is a
  new anonymous string each mount.
- `crates/core/fs/src/main.rs:219,283` resolves the default ACL subject from the same key, so **any ACL grant
  written against the default subject is dead on the next boot**.
- The node-id-reuse guard at `crates/core/fs/src/namespace.rs:147-152` ("a restart with the same author can't
  reuse a node id") never engages, because the author is never the same twice.

**Resolved.** The mount binds under the machine's device key, so the `NodeId` *is* the device's
Ed25519 public key and is unchanged across a remount; a device key that will not load fails the
mount rather than falling back to a random one. `bind_endpoint` is split into
`bind_endpoint_with_key` and `bind_ephemeral_endpoint` so the random-identity path is named at
every call site. Held by `crates/core/fs/src/identity.rs::tests::bound_endpoint_is_named_by_the_device_key`
and `::the_device_identity_is_the_iroh_key_and_survives_restart` (phase
`identity_survives_a_restart`).

---

## P0-4 — The image cannot be installed, so no boot-chain claim in this file was ever testable

`os/usr/lib/bootc/install/40-tilo.toml` sets `bootloader = "systemd"`. Every `bootc install` against
a Tilo image therefore ends at the bootloader step:

```
Bootloader: systemd
error: Installing to filesystem: bootupd is required for ostree-based installs
```

bootc has two install backends and only the **composefs** one can plant systemd-boot. The
**ostree** backend — what bootc-image-builder, Anaconda's `ostreecontainer`, and `tilo-install` all
drive — matches on the resolved bootloader in `install_with_sysroot()` and, for `Systemd`, does
nothing but `anyhow::bail!("bootupd is required for ostree-based installs")`. The single caller of
bootc's `install_systemd_boot()` is `crates/lib/src/bootc_composefs/boot.rs`. This is unchanged on
bootc `main`, so it is not a version to wait out. bootc-image-builder exposes no
`--composefs-backend` flag, and that backend is otherwise only auto-selected for a unified kernel
image, which the Tilo kernel is not.

So `bootloader = "systemd"` is not a slower path or a fallback — it is an image that cannot be
installed, on a VM or on hardware.

The near-miss worth recording: the image *also* has inconsistent bootupd state, and it looks like
the cause. `rpm -e --nodeps` of `grub2-*`/`shim-x64` (P1-1) empties the payload dirs under
`/usr/lib/efi/<component>/<rpm_evr>/EFI/` while
`/usr/lib/bootupd/updates/EFI.json` still reads `grub2-1:2.12-60.fc44,shim-16.1-5`. But repairing
that metadata cannot fix the install, twice over: the bail happens before bootupd is consulted at
all, and bootupd 0.2.35's EFI component knows only grub2 + shim — `bootupctl backend
generate-update-metadata` re-derives the *same* grub2+shim names from the emptied directories and
exits 0. There is no metadata that describes systemd-boot for it to write.

Why it went undetected for a month: the container image built, linted, signed, and pushed cleanly,
and that is all CI does. Nothing in CI installs the image, so CI was green throughout. The
verification failure it caused was read as a VM problem.

This is the reason `P1-2` ends with *"Not yet confirmed by booting an encrypted install"*, and the
reason a missing initramfs survived so long unnoticed: nothing ever got as far as installing, so no
boot-chain claim in this file — Secure Boot, `lockdown=integrity`, PCR binding, LUKS unlock — had
ever been observed on a running system.

**Fix direction:** the bootloader has to be one bootc's ostree backend can plant, which today means
GRUB via bootupd, which means `grub2` + `shim-x64` stay in the image rather than being deleted after
the fact. "Put them back" is *not* a `dnf install`: they are inherited from the
fedora-bootc base, and once this file stopped installing them they also left the frozen RPM
snapshot, so the fix is to stop removing them. Keeping systemd-boot is possible only by moving to
bootc's composefs backend — a change to how the root filesystem is composed, not a bootloader
swap, and a decision to take deliberately.

**Confirmed against a real install.** With the GRUB stack restored and `bootloader = "grub"`,
bootc-image-builder runs to `Build complete!` and writes a qcow2: bootc reports `Bootloader: grub`,
`Installing bootloader via bootupd`, `Installation complete!`, and the ESP carries
`EFI/fedora/{shimx64,grubx64,mmx64}.efi` + `grub.cfg` + `EFI/BOOT/BOOTX64.EFI`. That disk boots
under OVMF through GRUB 2.12 into the Tilo kernel (`Linux version 7.0.14 (tilo@tilo-build)`, with the
`kargs.d` hardening set applied) and reaches `multi-user.target` and `graphical.target`, with
`greetd` and `fs.service` up. An encrypted install driven from that booted image
(`os/dev/test-encrypted-install.sh`) also completes — LUKS2 root, `rd.luks.uuid=…tpm2-device=auto`
kargs, kernel and initramfs both on `/boot` with an `initrd` line in the BLS entry — and the
resulting disk boots far enough to run early userspace, find the LUKS device, start
`systemd-cryptsetup@…`, and ask for the unlock secret. So the initramfs and the LUKS unlock path
are real, and `P1-2`'s "`--encrypt` and the custom kernel appear mutually exclusive" is now
disproved rather than unverified.

**What is still not proved: the root filesystem opening.** Both encrypted runs stop at the unlock
prompt and stay there, and the reason is enrolment, not the boot path. An offline `cryptsetup
luksDump` of the `--no-tpm --passphrase hunter2` target shows the LUKS2 header carries **exactly one
keyslot**, keyslot 1, bound to token `0: systemd-recovery`:

```
Keyslots:
  1: luks2
	PBKDF:      pbkdf2
Tokens:
  0: systemd-recovery
	Keyslot:    1
```

There is no passphrase keyslot, so typing `hunter2` at the boot prompt is rejected and the prompt
repeats — observed directly. Three separate defects sit behind that, recorded below as `P1-2a`,
`P1-2b` and `P1-2c`. All are distinct from this finding, and all three have a single common
character: **each one reported success, or reported nothing, while doing nothing.**

Also worth confirming on real hardware: the `--tpm` run reached `Please enter recovery key` rather
than unsealing, having logged `Expecting device dev-tpm0.device`. PCR 7 measures Secure Boot policy
and the volume is sealed inside the installer host then opened on a different machine boot, so a
broken seal is the expected outcome of sealing across that boundary rather than evidence about a
real machine. `P1-2a` supplies a second, simpler explanation that has to be excluded first: on that
run **no TPM key slot was ever enrolled**, because enrolment exited before reaching the TPM branch.
Falling back to the recovery key is the correct behaviour for a volume with no TPM slot.

**Superseded.** The fix direction above (keep GRUB on the ostree backend) is not what shipped.
Tilo moved to bootc's composefs backend, which is the one that can plant systemd-boot
([composefs-decision.md](composefs-decision.md)): `os/usr/lib/bootc/install/40-tilo.toml` sets
`bootloader = "systemd"` again, `os/Containerfile` still removes shim and the GRUB stack, the
image builds a UKI with `bootc container ukify`, and `os/dev/disk-image.sh` installs with
`systemd-repart` plus `bootc install to-filesystem` instead of bootc-image-builder. The
"Confirmed against a real install" evidence above was taken on the earlier GRUB/ostree image and
is not evidence about the current one; current boot evidence is in
[boot-chain.md](boot-chain.md).

---

## P1-2a — `enrol` exits after the recovery key, so every later factor is silently skipped

**FIXED.** `os/usr/libexec/tilo-disk-encrypt`, `cmd_enrol`. The recovery key was read back out of
`systemd-cryptenroll` by matching eight groups of six lowercase letters:

```bash
rec_key="$(printf '%s\n' "$rec_out" \
  | grep -oE '[a-z]{6}-[a-z]{6}-[a-z]{6}-[a-z]{6}-[a-z]{6}-[a-z]{6}-[a-z]{6}-[a-z]{6}' \
  | tail -1)"
```

systemd emits eight groups of **eight** — `ngfnerci-tejvujuv-dkhcejht-jbkvnuhu-…` — so the match
never succeeded. The script runs under `set -euo pipefail`, and a command substitution in an
assignment carries the pipeline's status, which `pipefail` sets to `grep`'s 1. **The assignment
therefore terminated `enrol`**, three lines after the recovery key was enrolled and before any
other factor. The `[ -n "$rec_key" ] || rec_key=…` fallback on the next line was unreachable, which
is why it never compensated.

Consequences, all observed:

- No passphrase key slot on the no-TPM path, so `--passphrase`/`--pin` was a silent no-op and the
  disk could not be opened by the secret its owner had just been asked to invent.
- No TPM key slot on the TPM path either — the `--tpm` run's fallback to the recovery key was not a
  broken PCR seal, it was an absent slot.
- The recovery key was never printed, so the one factor that *was* enrolled was unknown to anyone.
- `finish` then removed the throwaway install slot, as designed, leaving a single slot bound to a
  `systemd-recovery` token whose value had never left the process that generated it.

Reproduced exactly against a throwaway LUKS2 volume, using the shipped script and a container's
absent `/dev/tpm*` as the no-TPM machine: `enrol` printed `enrolling the recovery key…`, exited 1,
left two slots (install + recovery), and `cryptsetup open --test-passphrase` rejected the
passphrase that had been supplied. After the fix: exit 0, three slots, and both the passphrase and
the printed recovery key open the volume.

The fix reads the key off **stdout**, where `systemd-cryptenroll` puts the key and nothing else,
instead of pattern-matching the prose on stderr, and verifies each factor with `cryptsetup open
--test-passphrase` before reporting it enrolled. If the recovery value cannot be read back or does
not open the volume, enrollment now fails while the temporary install key still exists; finishing
without a usable off-device recovery factor is not allowed. It also normalises the pin file's bytes
— a key file is taken as the passphrase verbatim, so a trailing newline would enrol a secret that
cannot be typed at a boot prompt.

**Regression check:** `os/tests/luks_enrolment.sh`, wired into `os/Containerfile` so it runs at
image build time. It asserts the *opening*, not the exiting: the supplied passphrase opens the
volume, the printed recovery key opens the volume, and three slots exist before `finish`. A build
container has no `/dev/tpm*`, so the build exercises exactly the no-TPM path that was broken.
It fails 6 of its 8 assertions against the pre-fix script and passes all 9 against the fixed one.

---

## P1-2b — the harness discarded every step's exit status, and with it the recovery key

**FIXED.** `os/dev/test-encrypted-install.sh`. Every step ran as
`runscript … | tee "$OUT/0N-…" | tail -N`, and a pipeline's status is its last command's, so `tail`
made every step look successful. `enrol` had been exiting 1 for as long as `P1-2a` existed and the
run carried on to install, `finish`, and boot a target with no usable unlock factor.

The same step is the only one that prints the recovery key. With the step dying after its first
line and no passphrase slot enrolled, the finished target had no factor anyone could use — the run
destroyed the only evidence of the one factor it had managed to enrol.

Replaced with a `step` helper that keeps the full output in a file, shows a tail, and **returns the
step's own status**; every caller now stops on failure with a message naming the artefact. The
recovery key is extracted from the enrol output, saved to `$OUT/recovery-key.txt`, and printed in
the verdict.

**Regression check:** the enrol step is now `step … || die`, so a non-zero `enrol` fails the run
instead of being absorbed. `os/tests/luks_enrolment.sh` catches the underlying cause without a VM.

---

## P1-2c — the harness reported absence when it was watching the wrong surface

**FIXED.** `os/dev/test-encrypted-install.sh` waited for the unlock prompt by grepping the serial
log, but the installed kernel gets no `console=` karg, so the serial line carried the GRUB menu and
then nothing at all — the whole 8 KB log was firmware output. The run printed
`NO passphrase prompt within 150s` about a system that was sitting at its passphrase prompt, and
that false finding is what sent the previous investigation to the boot chain instead of to
enrolment.

This is the defect to be most careful about: a harness that cannot distinguish *did not happen*
from *I could not see it* produces false findings, and this one did.

Three changes, because instrumenting the log is not by itself enough:

1. The installed boot entry is instrumented with `console=ttyS0,115200 console=tty0`. Order is
   load-bearing — `ttyS0` first so the kernel and systemd copy their log to the serial line, `tty0`
   **last** so `/dev/console`, where the prompt is written and where a key typed through the
   monitor arrives, stays the VGA console.
2. Before drawing any conclusion the run checks whether a kernel marker reached the serial line at
   all, and reports `CANNOT OBSERVE` rather than absence when it did not.
3. The verdict no longer rests on spotting a prompt. It is taken from whether the installed system
   can be **logged into**, which is a fact about the system rather than about what the harness
   managed to see, and the proof step then reads the running system's own `cryptsetup luksDump`.

Also fixed here: `--no-initrd` expanded to a shell string the guest ran as a command name, so the
`initrd` line was never removed and the mode could not have reproduced the pre-initramfs state it
exists to reproduce. It now edits the entry guest-side and asserts the line is gone.

**Regression check:** the harness asserts its own instrumentation — it fails the layout step if
`console=ttyS0` is absent from the installed entry, and fails the run if `--no-initrd` was asked
for and the `initrd` line survived. Neither can now pass while being unobservable.

**Not yet proved end to end.** The three-mode boot proof (`no-tpm`, `noinitrd`, `tpm`) has not been
run against these fixes, because the image build on the development host currently fails before it
produces an installable image — see `P1-2d`. `P1-2a` is proved at the source against a real LUKS2
volume; `P1-2b` and `P1-2c` are proved structurally, not through a boot.

---

## P1-2d — the image build corrupts its own rpmdb, reproducibly, and blocks every boot proof

**MITIGATION IMPLEMENTED; full pinned-image proof pending.** This is unrelated to disk encryption
other than by blocking its verification. Four consecutive historical `podman build` runs of
`os/Containerfile` on the development host failed in the OS assembly stage, three of them at the
same step:

```
Transaction failed: Rpm transaction failed.
  - avahi-libs(x86-64) = 0.9~rc2-8.fc44 is needed by avahi-glib-0.9~rc2-8.fc44.x86_64
  - fuse3 is needed by xdg-desktop-portal-1.22.1-1.fc44.x86_64
Error: building at STEP "… dnf install -y … xdg-desktop-portal …"
```

dnf's resolver and librpm's transaction check disagree about what is installed. In the last good
layer, `rpm -q fuse3` reports `fuse3-3.18.2-1.fc44.x86_64` while
`rpm -q --whatprovides fuse3` reports `no package provides fuse3`, and `rpm -Va fuse3` lists
`fuse-common` and `fuse3-libs` as unsatisfied although both are installed. The package records are
present; the **Provides index rows for the packages installed a step earlier are missing**.

The layer carries a stale `rpmdb.sqlite-shm` beside a zero-length `rpmdb.sqlite-wal` — sqlite
WAL-mode sidecar files that should never be committed into an image. The signature fits a WAL that
was not checkpointed before podman committed the layer: rows already in `rpmdb.sqlite` stay
readable, rows still in the WAL are lost. Which packages lose their Provides varies between runs,
which is what an unflushed-buffer race looks like rather than a deterministic bug.

Excluded: the pinned base image is intact (`--whatprovides` resolves there);
`--source-date-epoch`/`--rewrite-timestamp` are not the cause (the failure reproduces without them,
and the `.......T.` entries in `rpm -Va` appear in the pristine base too); a single dnf step under
those flags does not corrupt anything; and it is not the disk, which had 38 GiB unallocated and
12 GiB of free memory on the final attempt. `rpm --rebuilddb` does not repair it and cannot — it
rebuilds indexes from headers that are themselves missing.

The near-miss worth recording: this is the failure mode `os/dev/build-image.sh` already documents
as *"a disk that fills mid-build can leave a cached layer holding a corrupt RPM database, which then
surfaces as dnf insisting that packages the base image plainly has are missing"*, with
`TILO_BUILD_ARGS=--no-cache` offered as the way out. `--no-cache` does **not** help: it prevents
inheriting a corrupt layer but not producing one.

**Implemented mitigation:** every rootfs RPM transaction now ends in
`os/scripts/finalize-rpmdb.sh`. It rebuilds the SQLite database onto a fresh inode, verifies it,
proves the file index still maps `/usr/bin/basename` to `coreutils`, and removes WAL/SHM only after
the last RPM reader exits. The finished image repeats the database/file-index checks and rejects
either sidecar. A clean Fedora 44 container probe on 2026-09-17 exercised the helper against the
real RPM backend and passed the rebuild, ownership lookup, sidecar-absence, and `rpm --verifydb`
checks.

What remains unproved is the original failure boundary: a complete Tilo image assembly followed by
the encrypted three-mode boot proof. Local assembly currently stops earlier because the pinned
Tilo RPM/kernel registry requires credentials unavailable to the development container; CI remains
the authoritative end-to-end exercise. Do not call this defect closed until that build crosses
multiple layer boundaries and boots the resulting image.

---

## P1-1 — Secure Boot is removed from the image, and dependent hardening is inert

`os/Containerfile:498` runs `rpm -qa | grep -E '^(shim-x64|grub2-)' | xargs -r rpm -e --nodeps`,
deleting shim and the GRUB stack, then installs `systemd-boot-unsigned` (`:497`). The kernel is
swapped for a locally built one with `--nogpgcheck` (`:640-648`). No `sbsign`/`pesign` exists
anywhere in the tree.

Knock-on effects:

- `lockdown=integrity` (`os/usr/lib/bootc/kargs.d/01-hardening.toml`) never engages — the kernel
  enters lockdown from firmware only under Secure Boot.
- TPM PCR 7 measures Secure Boot state, so binding LUKS to it carries no meaning as configured.
  No `--tpm2-pcrs` is set anywhere; the `bootc` default policy is inherited unexamined.
- `keys/tpm2-pcr-signing.public.pem` is baked to `/usr/share/tilo/` (`os/Containerfile:427`) and
  read by nothing.
- `docs/security/boot-chain.md` describes a chain — *"firmware → shim (MS-signed) → GRUB (Fedora-signed) →
  kernel (Fedora-signed)"* — that the image explicitly deletes. The document is stale and
  actively misleading.

**Superseded by owner-enrolled Secure Boot; hardware proof open.** The image still removes shim and
GRUB and installs `systemd-boot-unsigned` (`os/Containerfile`), so nothing is signed by Microsoft
or Fedora. Instead the owner's keys sign the boot chain: `os/usr/libexec/tilo-secureboot`
generates keys, signs, enrolls the keys and seals the db key, and the `tilo-secureboot-sign`
path, timer and shutdown units re-sign after an update. The UKI is built with
`bootc container ukify`, and `tpm2-pcr-signing.public.pem` is installed by the `91tilo-rollback`
dracut module. Secure Boot, and with it the firmware-driven protections above, is therefore
active only after the owner runs `tilo-secureboot enroll`; a machine that never enrolls boots
unsigned. "No `sbsign`/`pesign` anywhere in the tree" is no longer true.
[boot-chain.md](boot-chain.md) now describes this chain. Per-device firmware enrollment needs a
hardware matrix.

---

## P1-2 — Disk encryption is opt-in, TPM-mandatory, and conflicts with the initrd-less kernel

`os/usr/libexec/tilo-install:276-289` — `BLOCK_SETUP` defaults to `direct`; encryption requires
`--encrypt`. `tilo-install:176-178` aborts if neither `/dev/tpmrm0` nor `/dev/tpm0` exists, so there
is **no passphrase-only encryption path** — a machine without a TPM gets no encryption at all.

Separately, `os/etc/kernel/install.conf` sets `initrd_generator=none` and `os/Containerfile:654`
does `rm -f /boot/initramfs-*.img`. A LUKS root needs early **userspace** to unseal the TPM and open
the mapping; static drivers let the kernel mount root but cannot run `systemd-cryptsetup`. No
`crypttab`, dracut config, or conditional re-enable exists in `os/`.

`--encrypt` and the custom kernel therefore appear mutually exclusive. ~~Not yet confirmed by
booting an encrypted install~~ — **DISPROVED.** An encrypted install of the image boots through
GRUB 2.12 into kernel 7.0.14, and dracut's early userspace runs: it finds the LUKS device by
`rd.luks.uuid`, starts `systemd-cryptsetup@luks-…`, and asks for the unlock secret. A kernel that
could not run early userspace could not have reached that prompt, so the claim is false. It was
never tested together with `--encrypt`, which is the actual finding — see `P0-4` for why nothing
was ever installed, and `P1-2a`/`P1-2b`/`P1-2c` above for the enrolment and harness defects that
kept it looking true for another week after `P0-4` was fixed.

The enrolment sequence had been "verified against loopback LUKS + swtpm". That verification
asserted the commands exited, not that the resulting volume opened by the secret it had just been
given — which is exactly how `P1-2a` survived it, and why its replacement
(`os/tests/luks_enrolment.sh`) asserts the opening rather than the exiting.

**Resolved in source.** Every native install is encrypted: `os/usr/libexec/tilo-install` sets
`ENCRYPT=1` unconditionally and refuses to run without `--pin`, the startup secret. A TPM is no
longer required: the short-PIN TPM2 policy is used only when a TPM is present and
`tilo-verified-boot-install-preflight` passes, and otherwise the same input is enrolled as an
ordinary strong passphrase, checked by `tilo-startup-secret-policy`. `os/etc/kernel/install.conf`
no longer exists; the image builds its initramfs with an explicit dracut call in
`os/Containerfile`, carrying the `91tilo-rollback` module. The
enrolment itself is held by `os/tests/luks_enrolment.sh`, which runs during the image build and
asserts that each factor opens the volume. A boot of the current image to an opened root on real
hardware is not recorded here.

---

## P1-3 — MLS does not rekey on member removal

`crates/core/key-group/src/group.rs:399-404` (as found) — `remove_member` is a `todo!()`. The design
guarantee is that the group key rotates on *every* membership change; removal is the case that
matters, and it panics. The in-source workaround is "mint a fresh channel and invite only the
desired members".

Historically `key-group` was a **dev-dependency** of the session, so MLS was
compiled only for tests and absent from application endpoints.

**Library defect resolved; production integration remains open.**
`KeyGroup::remove_member` now creates and merges an OpenMLS removal commit
and returns its serialized bytes for fan-out. Existing members process the same
commit, and the removed member becomes inactive after processing it. The
two-member convenience admission now refuses once an existing peer would need
a commit, so multi-party admission cannot silently discard epoch state. Held by
`third_member_joins::members_who_miss_or_are_removed_by_a_commit_cannot_decrypt_after_it`
(phase `removal_commit_advances_survivors_and_excludes_removed_member`) and
`third_member_joins::a_third_member_joins_and_everyone_can_talk` (phase
`multi_party_add_cannot_drop_the_commit`). Production brokers now validate
route-bound signed metadata and relay opaque MLS payloads byte-for-byte, while
`ui::collaboration` can encrypt/decrypt after a trusted caller installs the
exact route's `KeyGroup`. The crypto layer now supplies vault-key-sealed
atomic OpenMLS state, signed revision-bound governance frames, a durable
targeted Welcome/commit/removal journal, partial-failure rollback, and a
snapshot-acknowledged plaintext check. The session now has a broker-internal,
handle-only workspace authority transaction with idempotency and crash recovery
tying those primitives to role admission/revocation. Production broker startup
installs the Secret Service provider with no automatic file-key fallback; a sealed owner-only
file store is used only when `TILO_SECRETS_DIR` is set explicitly (headless machines;
`crates/platform/tilo-secrets/src/lib.rs`, acknowledged in
`crates/core/session-client/src/workspace_keys/vault.rs`). Its document
store fsyncs encrypted compaction snapshots before minting route-bound receipts;
restart, wrong-route and tamper behavior are covered by hermetic provider tests.
The remaining work at the time was user-facing device/member provisioning and
recovery UX, plus an authenticated peer-control adapter that drains and
acknowledges the already durable targeted governance outbox. The ciphertext
document server is intentionally not that adapter; it must never broadcast
Welcome bytes.

**Production adapter now present.** The device's key service
(`crates/core/tilo-workspace-service/src/own_device/key_service.rs`) opens
`key_group::WorkspaceKeys` (`crates/core/key-group/src/encryption.rs`) for every workspace the
device takes part in: it reconciles each MLS group with the workspace's access policy, so an
invite, a removal, a role change that ends access or a revoked device becomes one commit
(`GroupPeer::reconcile`/`stage_reconcile`, `crates/core/key-group/src/peer.rs`, staging removals
and admissions together), and the commit is published as signed governance
(`NeighbourMsg::MlsGovernance`) until the transport takes it. Held by
`key-group/src/encryption_tests.rs::an_announced_revocation_is_enforced_at_once_and_idle_groups_park`,
`a_new_group_is_encrypted_from_creation_and_follows_the_policy`,
`delivery_survives_a_network_outage` and
`observing_live_keys_never_opens_a_group_or_rejoins_after_removal`, plus
`key-group/tests/third_member_joins.rs::members_who_miss_or_are_removed_by_a_commit_cannot_decrypt_after_it`
and `key-group/tests/content_history.rs::membership_changes_settle_one_agreed_keyring`
(phase `removed_member_cannot_read_content_sealed_after_removal`).
Key holders admit per workspace; Read inside a workspace is no key boundary, see `P1-11`.
Provisioning and recovery UX were not assessed here. Rechecked against source on 2026-12-04, and
`third_member_joins` and `membership_changes_settle_one_agreed_keyring` pass.
A session whose key state does not open holds no keys (nothing opens, nothing is sealed) and
logs why (`crates/core/session-client/src/session.rs::open_keys`).

---

## P1-4 — The signed-op validator is never fed in production

The 8-step (extended to 9) validation pipeline in
`crates/core/collab-types/src/validator.rs:589` is implemented and thoroughly tested, and the
broker's default state is correctly fail-closed (`crates/desktop/session/src/app_wire.rs:797-800`: an
empty `authorised_signers` rejects every signed op).

But `register_channel_state` has no non-test caller, and no production path mints a
`RoleAttestation`. `CollaborationManager::set_identity` / `with_identity` likewise have no callers
in `crates/desktop/session/`, `crates/ui/ui-core/`, or `apps/`. Roles are therefore advisory in practice.

`Space` (`crates/core/collab-types/src/space.rs`) has zero consumers outside its own crate and
tests. A channel-browser widget with no shell call site has since been removed.

**Resolved.** Every document write now enters through one production admission
path, `StatePeer::admit_document`
(`crates/core/tilo-peer-state/src/state/admitting.rs`). Before an op is
recorded or fanned out it must name the workspace and route it claims, be the
device key its transport was authenticated as, carry a signature that verifies
(`collab_types::verify_op`), fall inside the five-minute clock window for a
live write (`verify_inbound_time`; a host-replayed retained write is exempt from
the past edge only, `validate_replayed_inbound_op`'s rule), advance its author's
per-author sequence without repeating a redacted op (`validate_log`), and hold
the role and grants the workspace's current state gives it
(`authorize_document`). The parser and decision primitives remain in
`crates/core/collab-admission`; `crates/core/collab-types/src/validator.rs`
holds the time, signature and log checks. Held by
`crates/core/collab-admission/tests/validator.rs::the_validator_admits_only_fresh_granted_well_formed_ops`
and `crates/core/tilo-peer-state/src/state/admitting_tests.rs::a_genuine_operation_carried_beside_a_row_it_did_not_sign_is_refused`
(the first passes on 2026-12-04).

---

## P1-5 — No lock on suspend; idle auto-lock off by default

`crates/os/power/src/service.rs:255-265` handles `PrepareForSleep`: the `true` branch only logs.
Nothing locks the session before sleep or on resume, so suspend-then-open-lid lands in an unlocked
session. `crates/os/power/src/logind.rs:19-20` documents this as working — *"so the compositor
can lock before the machine sleeps"* — which is not implemented.

`crates/desktop/compositor/src/idle.rs:107-113` defaults `lock_timeout` to `None`; idle auto-lock is
reachable only via `TILO_IDLE_LOCK_SECS`.

**Resolved.** The power service maps `PrepareForSleep(true)` to
`PowerSignal::PreparingForSleep` (`crates/os/power/src/service.rs`), and the compositor
answers it with a mandatory lock before sleep (`IdleState::prepare_for_sleep` in
`crates/desktop/compositor/src/idle.rs`); the resume edge resets idle state. The compositor
defaults both blanking and locking to five minutes; an explicit `TILO_IDLE_LOCK_SECS=0` remains the
documented opt-out for idle locking only. Unit coverage pins the sleep-edge mapping and secure
default. `locking_requires_authentication_to_clear` in `crates/desktop/compositor/src/idle.rs`
covers the idle, requested and resumed lock transitions, and
`the_policy_is_the_idle_timer_the_session_runs_on` in `crates/desktop/session/tests/power.rs`
covers the policy the live session runs on; the lock screen's own keyboard, a refused
control-socket snapshot and a touch unlock need a display, so that journey runs in the VM
acceptance suite (W21) and not in default CI.

---

## P1-6 — TOTP vault key still sits beside its ciphertext

The accounts vault half is closed: production account-vault keys now prefer
the freedesktop Secret Service, migrate a verified local key into it, and
remove the adjacent copy only after a read-back match. A headless environment
without Secret Service retains a visibly reported owner-only fallback.

The authenticator vault is closed too: normal desktop sessions keep its key in
Secret Service, verify a migrated key by reading it back, and only then remove
the adjacent owner-only fallback. Headless/compatibility sessions retain the
same explicitly documented fallback rather than silently losing the vault.

The identity defect is closed: schema-1 plaintext records migrate to public
metadata plus Secret Service storage (or a truthful host-only 0600 fallback),
and apps receive an app-scoped signing socket rather than a mounted key file.

The per-person device-context store is closed too. `crates/integrations/accounts/src/sealed_blob.rs`
now takes its key from the caller and reads or writes no key file, and
`crates/core/person-services/src/person_device_context.rs` derives that key from the key of the
device serving the person, bound to the person, under its own derive-key label
(`"tilo device context store key v1"`). That is the identity path the person services already
have: they derive an app's device key from the same workspace-service device key in
`vault_release.rs`. The person's root seed is not in the process where they run (a server or a
joined device holds only its certified device key), so a root-derived key is not reachable there.
No key file is written beside the blobs and an old `vault.key` is no longer read, so a blob opens
only under the device key it was sealed with. `accounts/src/vault.rs::explicit_root_backend` is
unchanged: it serves stores of another root (a capture, an imported copy, a test's) opened by
`open_in`, where no identity for that root exists in the process, and the person's own account
vault uses the platform secret store with its documented fallback. Held by
`person_device_context::tests::a_device_context_store_opens_only_with_the_persons_key_and_writes_none_beside_it`
and `accounts::sealed_blob::tests::round_trip_fail_closed_and_bounds` (both pass on 2026-12-04).

**Resolved by redesign.** The authenticator no longer has a vault file. Each account's seed is a
code generator item in the workspace's vault, which makes each code where the seed is
(`crates/integrations/accounts/src/vault_items/codes.rs`), and the app's record names accounts
without holding a seed. The app's own secret store went with the Rust app; a seed reaches no app
process and no record.

Identity storage uses the standard libsecret `secret-tool` client when an
unlocked freedesktop Secret Service is available.

**Residual: the device-context key is the device's, not the person's.** On the OS layout the
device key is an owner-only file of the daemon account (`tilo-device-identity`), as the blobs
are, so a process that reads that account's files reads both. What the fix removes is a key kept
in the store's own directory: a copied or backed-up blob directory opens on no other device.

---

## P1-7 — The base-image digest pin expires in about a day, so cross-time reproducibility is half true

As found: `os/Containerfile:67,88,208`, `os/Containerfile.host:25,61`, `os/kernel/Containerfile:41`
— all pinned `FROM quay.io/fedora/fedora-bootc@sha256:…`. Digest pinning is the right instinct, but
Fedora rebuilds the `fedora-bootc:44` tag daily and garbage-collects the manifest it replaces
almost immediately, so the pin resolves for roughly one day.

Observed twice:

- A digest pinned on 2026-06-30 was gone by 2026-07-30 (`manifest unknown`), breaking every image
  build at its first `FROM` — including `snapshot-rpms`, which resolves the frozen package set
  against that same base. The failure is self-blocking: the package set could not be refreshed
  either.
- Repinned 2026-07-30 to `sha256:c466de53…`; `snapshot-rpms` succeeded with it (run 662). By
  2026-08-01 that one-day-old digest was also gone (run 726), confirmed independently with
  `skopeo inspect`.
- Meanwhile `main` carried a third digest, `sha256:a0fc5a3b…`, and every `build-image` run against
  it on 2026-08-01 failed the same way (runs 722, 724, 727, 730, 733, 736, 738). The OS image had
  not been buildable from `main` all morning, and nothing about it was specific to any of those
  commits.

`docs/supply-chain.md` claims builds are reproducible across time. `set-<fingerprint>` resolution +
`os/Containerfile.rpms` genuinely deliver that for the package set, but the base underneath
evaporates, so a rebuild weeks later does not merely differ — it does not run. Supply-chain
integrity rests on the pin being real rather than aspirational: a pin that reliably fails is one
"just point it at whatever resolves today" away from becoming an unpinned build under deadline
pressure, and the frozen RPM set would then be resolved against an unrecorded base.

**Fix direction:** mirror the base into `registry.tilo.so/tilo/fedora-bootc` and pin against the
mirror — the same shape `os/Containerfile.rpms` + `snapshot-rpms` already use for packages, since
our registry collects nothing. Copy with the multi-arch index intact. Fixed on this branch: the
`mirror-base` workflow plus `os/base-snapshot.env` (`BASE_REF`), consumed by every Containerfile
as a `--build-arg`. The workflow has since been replaced by `os/dev/ensure-base-mirror.sh`;
`BASE_REF` in `os/base-snapshot.env` still pins `registry.tilo.so/tilo/fedora-bootc` by digest.

Two adjacent holes in the same guarantee were found alongside it:

- `os/containers/tilo-server/Containerfile`'s runtime stage built `FROM quay.io/fedora/fedora-minimal:44`,
  a floating tag — it never breaks, it just silently changes, so the server image was not
  reproducible across time. **Closed:** the runtime stage of every server image that ships
  without a bootc base (the server, the API server, the VM host, the agent host) is pinned by
  digest from `registry.fedoraproject.org`, which keeps the digests quay.io prunes — the same pin
  the Lounge and the browser runtime already carry, so a pin there keeps resolving and no mirrored
  copy is needed. `BASE_REF` stays the bootc base: the runtime's minimal base is a second, separately
  pinned base instead of a reuse of a ~1 GB image with a kernel in it.
- `os/Containerfile`'s `wpe-builder` stage installs its build deps with `dnf builddep
  webkitgtk6.0` against live Fedora repos, a deliberate exception noted in the file. That much is
  still open. (**Closed by removal:** the browser moved from WPE to a Chromium engine and the
  `wpe-builder` stage no longer exists; the history below is kept as written.) The stage was also **entirely broken**, and unpinned turned out to mean unwatched in
  the strongest sense: nobody noticed, because the base `FROM` above failed first and the layer
  cache served the stage before that. Once the base pin was fixed and the stage actually ran, it
  had five independent defects stacked behind one another, each only visible after the previous
  was fixed. The image now builds end to end — run 811, signed and pushed.

  1. `build-wpe.sh` exported `PKG_CONFIG_SYSROOT_DIR=/wpe` to bridge the staged installs' unstaged
     `${prefix}`. A sysroot is a blanket rewrite — pkgconf prepends it to every `-I`/`-L` it
     emits — so system libraries in the real `/usr` were relocated too and libwpe's CMake configure
     died on `Imported target "XkbCommon::libxkbcommon" includes non-existent path
     "/wpe/usr/include"` (run 742). Now `PKG_CONFIG_RELOCATE_PATHS`, which derives each `${prefix}`
     from its own `.pc` file's location and so relocates only what was actually staged.
  2. libwpe's `wpe.pc.in` hardcodes `libdir=${exec_prefix}/lib` while the library installs into
     `CMAKE_INSTALL_LIBDIR` (`lib64`). An unstaged install survives that because the linker
     searches `/usr/lib64` by default; a staging root does not, and wpebackend-fdo failed to link
     with `cannot find -lwpe-1.0` (run 754). The installed `.pc` is now corrected.
  3. The WPE port's `ENABLE_WPE_PLATFORM_DRM` needs libinput and libudev, which the *GTK* port's
     builddep never pulls, so `find_package(LibInput)` failed (run 755). Added to the explicit
     package list the stage already keeps for this purpose.
  4. With the engine finally built, the Rust builder could not find `wpe-webkit-2.0` (run 758).
     The `.pc` was present; it declares `Requires: glib-2.0 libsoup-3.0 wpe-1.0 wpe-platform-2.0`,
     and pkg-config fails the whole lookup when one link in that chain has no `.pc` — reported by
     the pkg-config crate as the requested module being missing. The image ships `libsoup3` for
     the browser at runtime but the builder never installed `libsoup3-devel`.
  5. Linking `browser` then failed on hundreds of undefined `gst_*`/`epoxy_*`/`manette_*` symbols
     (run 773). The engine is *not* under-linked — ld says so first: `libgstreamer-1.0.so.0,
     needed by /usr/lib64/libWPEWebKit-2.0.so, not found`. 17 sonames, nine packages, absent from
     the builder.

  Each was found only by running the build; none is visible by reading it. Defect 5 also exposed a
  latent runtime bug that no build would ever have caught: four of those libraries — `atk`,
  `at-spi2-atk`, `libmanette`, `libxslt` — were missing from the *final image* too, so the browser
  would have failed to exec on a booted system.

  Guards now fail at the point of the mistake rather than somewhere downstream: every staged
  package must resolve to an include directory that exists *and* link a trivial program; each
  build step dumps its real output on failure instead of the `tail -1` that had been hiding the
  compiler error behind ninja's "build stopped"; and the hour-long engine compile streams progress
  rather than going silent, which had made three runner-level deaths (a Docker daemon that went
  away mid-build) indistinguishable from a hang.

## P1-8 — `catch_unwind` soft-fails are inert in release, so the compositor aborts at startup with no GPU adapter

`crates/ui/ui-core/src/warmup.rs:191`, `crates/desktop/session/src/run.rs:707`,
`crates/desktop/compositor/src/backend/headless.rs:77` (line numbers as found; now fixed)

Three call sites wrapped `ui::offscreen::OffscreenRenderer::new` in `std::panic::catch_unwind` to
degrade gracefully when wgpu finds no adapter. `[profile.release]` sets `panic = "abort"`
(`Cargo.toml:447`) — deliberately, and correctly, since a compositor cannot meaningfully recover
from a panic — under which the panic runtime aborts at the panic site and no unwinding, hence no
catching, ever begins. All three guards were inert in exactly the configuration that ships, and
`OffscreenRenderer::new`'s own doc comment told callers to use the mechanism that does not work.

The load-bearing one is `ui::warmup::spawn_warmup`, called on the compositor's real startup path
(`crates/desktop/session/src/main.rs:129`) from a `tilo-startup-warmup` thread. Its comment claimed *"A missing
adapter isn't fatal to the session — the compositor's real backend surfaces its own adapter error
later — so we swallow it here."* In a release build nothing is swallowed: on a machine where
adapter enumeration fails the session aborts before it ever reaches the backend that was supposed to
report the problem. The dev build degrades; the shipped build does not. The other two are the
test-control snapshot writer and the headless backend's renderer init, both documented as
never-panicking and neither of which was.

Found by verifying a claim, not by reading one: the resilience comment was checked against the
panic strategy the release profile actually sets.

**Fix direction (applied):** `OffscreenRenderer::try_new` returns `OffscreenError` instead of
panicking; `new` is retained for its many test/example callers and panics through it. All three
sites take the `Result`. `panic = "abort"` is unchanged. Pinned by
`warmup_degrades_silently_when_no_wgpu_adapter_exists` (`crates/ui/ui-core/tests/warmup_no_adapter.rs`), which
re-executes itself as a child with an empty wgpu backend set and an aborting panic hook — cargo
ignores `panic` on the test profile, so the strategy has to be emulated — and fails if the child
dies by signal rather than exiting. It first asserts no adapter is reachable, so it cannot pass
vacuously on a GPU host. Against the previous code the child dies with SIGABRT.

**Current source.** The fallible constructor is taken in
`crates/desktop/session/src/run.rs` and
`crates/desktop/compositor/src/backend/headless.rs`; the startup warmup no longer builds an
offscreen renderer at all — it only shapes on the shared font system — so
`warmup_degrades_silently_when_no_wgpu_adapter_exists` went with the stage it pinned. The
compositor reaches `ui::warmup::spawn_warmup` from `crates/desktop/session/src/main.rs`. `[profile.release]` has
since changed to `panic = "unwind"` so the compositor can restart its collaboration broker, but
`tilo-rt` installs a hook that aborts every panic outside
`tilo_rt::panic_boundary::isolate` (`crates/platform/tilo-rt/src/panic_boundary.rs`), so a bare
`catch_unwind` is still not a recovery path and `try_new` remains the fix.

**Residual:** `OffscreenRenderer::render` still `expect`s internally (`crates/ui/ui-base/src/offscreen.rs`, the
`render_to_texture` and buffer-map paths). Those were nominally inside the same dead
`catch_unwind`s, so nothing regressed, but a mid-render driver failure still aborts a release
build. Three later sites repeated the original mistake, a bare `catch_unwind` that a release build
never reaches because the hook aborts first: a search source
(`crates/desktop/desktop-search/src/workers.rs`), onboarding's identity work
(`crates/desktop/onboarding-session/src/ceremony.rs`) and the phone shell's read
(`crates/desktop/phone/src/view.rs`). Each now runs inside `tilo_rt::panic_boundary::isolate`, so
its recovery holds in release as it did in debug. The `catch_unwind` pair in `crates/core/key-group/src/group.rs:237,379` (now `:523`,
`:710`) was checked
and is *not* the same defect: it absorbs an openmls `debug_assert!(false, …)` that only fires in
debug builds, which is where `catch_unwind` works.

---

## P1-9 — A fetched namespace tree is not bound to the requesting workspace

`crates/core/fs/src/sync.rs`, `sync/session.rs`, `main.rs`

The namespace is one Automerge document per workspace, and nothing inside its bytes says which
workspace it is. Every path that accepts one from a peer checked the peer's certificate, but none
checked the tree against the workspace the ticket names:

- The sync ALPN (`tilo-fs-sync/0`) carried no workspace at all. `fetch_remote_doc` merged whatever
  document the peer sent, and both sides of `MODE_SYNC` fed any sync message into `sync_receive`.
  A home peer serves several workspaces under one device key, so a request could reach the wrong
  one, and a lying peer could serve any tree it held.
- A read-only device's per-request pull fetched the full document from any peer that had ever
  authenticated to it and merged it, with no check of the local policy at all.
- Bootstrap merged documents from every persisted content peer, including peers registered for
  another workspace and ticketless legacy entries.
- On the session protocol only the server compared the request's `workspace_id`. The client applied
  whatever `Sync` and `NamespaceChunk` frames came back.
- The exact-record share client ignored the response's session, so a snapshot from a session on
  another workspace or record was taken as the invite's.

Signed changesets (`PullChangesets`) were already bound: the signed header carries the workspace
and `apply_changeset` refuses a mismatch.

**Resolved.** Every namespace request names its workspace (`tilo-fs-sync/1`,
`tilo-fs-session/2`). Every namespace payload, whether a document, the changes beyond a set of
heads or a sync message, travels with a `NamespaceBindingV1`: the sending device's signature over
the workspace, the payload kind and the digest of the exact bytes. Receivers on both sides apply a
payload only after `sync::accept_namespace_payload` has accepted it. That check requires all of:

- the binding names the requested workspace;
- it was signed by the authenticated peer's own device;
- the bytes match the signed digest;
- the local policy lets that peer read the whole workspace (write it, for sync).

A host refuses a request for another workspace explicitly. Bootstrap takes the tree only from the
ticket's node and from persisted peers registered for the same workspace. The share client refuses
a snapshot whose session is not the invite's workspace and record. Held by
`crates/core/fs/src/namespace_binding.rs::tests`, the
`crates/core/fs/src/sync/tests.rs` tests from
`a_document_of_another_workspace_is_refused_although_validly_signed` to
`read_only_member_never_downloads_full_snapshot` (which replaced
`a_read_only_pull_merges_only_a_members_document_of_this_workspace`),
`crates/core/fs/src/sync/session/tests.rs` and
`crates/core/fs/src/record_repository.rs::tests::a_validly_signed_changeset_of_another_workspace_is_refused`.

---

## P2-1 — `PeerId` is a 64-bit fold of the public key

`crates/desktop/network-actor/src/behaviour.rs:98-107` derives the wire `PeerId` as a 64-bit FNV-1a fold of the
public key, and it is used as the `PeerIdentityStore` key. 64 bits is collision-findable. Note the
newer `PeerOrigin` (`crates/desktop/session/src/:109-127`) correctly carries the full base58 peer id —
the fold is the older path.

**Resolved.** No identity store keys on the fold. Peers are known by their authenticated
endpoint (`PeerOrigin` and the full `EndpointId` on every connection), and document authority
decides on the full device key: `StatePeer::admit_document` requires the op's author to be the
`[u8; 32]` key the transport authenticated, and its signature to verify against it
(`crates/core/tilo-peer-state/src/state/admitting.rs`). The `u64` fold survives in
`neighbour_wire::peer_handle` as a wire handle for presence/liveness and as a local routing key
(streams, seats, view records); a message carrying the wrong handle is refused, but the handle
never stands for a key in an authority decision. The one place the fold gated who may act —
remote input into a shared window — now also requires the input's authenticated endpoint to be
the endpoint the viewer asked from and the endpoint the person let control the window
(`window_share::may_act`, `crates/desktop/session/src/window_share.rs`), so another device whose
key folds alike acts in nothing. Held by
`crates/core/neighbour-wire/src/lib.rs::tests::peer_handle_is_fnv1a_of_the_device_key` and
`window_share::window_tracks::a_handle_is_no_membership_and_the_allowed_endpoint_alone_acts`
(the latter added here; both pass on 2026-12-04).

**Residual, read 2026-12-03.** Frames that carry no signature of their own (content wants,
liveness, presence) still name their device by the 64-bit handle, and
`crates/core/tilo-peer-state/src/frames.rs::from_device` matches on it. Its one caller,
`direct.rs::already_theirs`, decides only whether a frame goes back to the device it came from;
a colliding device misses an echo, and no authority rests on it. The two
`crates/desktop/session/...` and `network-actor` tests named above went with that code.

## P2-2 — Corrupt peer-key file silently rotates identity

`crates/desktop/network-actor/src/behaviour.rs:122-127` — if `/var/lib/tilo-fs/peer-key` exists but does not parse,
it is overwritten with a fresh keypair rather than raising. Identity loss becomes indistinguishable
from first run. The same function documents a known TOCTOU window between write and `chmod 0600`
(`:142-146`).

**Resolved.** An unreadable key file propagates as an error with the bytes left on disk, and the
compositor leaves peer sync off rather than syncing an unsalted id space. The key itself is now the
machine's one device key, so the compositor no longer keeps a network identity of its own.
The write goes through an atomic write-with-mode, closing the TOCTOU window. The compositor no
longer reads the key at all: its peer ids are folded from the endpoint key, and the device key is
the device daemon's alone, taken under an exclusive lock that refuses a second process. Tested by
`crates/core/tilo-device-identity/src/persist.rs::tests::device_keys_are_owner_only_created_once_and_never_rotated_silently`
and `crates/core/tilo-device-identity/src/persist/one_writer.rs::tests::a_second_process_taking_the_key_is_refused_naming_the_first`
(the first passes on 2026-12-04; its phase
`unreadable_device_key_raises_instead_of_rotating` is the exact case, and
`load_or_create_device_key` creates a key only on `NotFound` and reads an existing one through the
failing-closed reader).

## P2-3 — Revocation is modelled but undeliverable

`crates/core/tilo-user-identity/src/revocation.rs` implements signed revocation entries with
correct before/after-cutoff semantics (tested at
`crates/core/tilo-user-identity/src/revocation.rs::tests::revocations_verify_only_untampered_and_from_the_root`), but
`PeerIdentityStore::set_revocations` has no non-test caller and there is no distribution mechanism.

**Resolved.** Each workspace heartbeat now starts with an `IdentityHello` carrying the sender's
root-signed device certificate and additive revocation set. The receiver verifies the endpoint
key, certificate, every revocation signature, expiry, and revocation status before admitting any
production collaboration message; a later revocation removes the peer immediately. Revocation
also withdraws this machine's exported filesystem authority and stops the app identity broker
from signing locally. Held by
`crates/core/tilo-peer-state/src/state/personal.rs::a_revoked_device_writes_nothing_after_its_revocation`
(a heartbeat's hello is what admits a device, and its revocation removes it),
`crates/core/tilo-peer-state/src/direct.rs::a_revocation_refuses_only_the_device_its_own_root_certified`,
`crates/core/tilo-peer-state/src/admission_tests.rs::a_banned_person_cannot_redeem_an_invitation_until_unbanned`,
and `crates/core/tilo-identity/src/broker.rs::tests::identity_service_wire_is_pinned` with
`::privileged_moderation_signing_requires_the_selected_trusted_device`.


## P2-3a — A removed device's past is kept by its cut; the moment of distrust is not built

§3.4 of the design: removing a device takes its future, not its person's past, and where the past
ends is a place in each document, never a time.

**As built.** Before this entry every replica refused every change a removed device had ever
signed, at whatever time: a device added later, or one that came back, could read no document the
removed device had written into (four of the five scenarios of
`crates/core/session-client/tests/revoked_device_history.rs` failed, for each of the four reasons
alike). Now the device that writes a removal into a workspace's governance writes its cut beside it
(`crates/core/tilo-peer-state/src/removals.rs`); a removed device's change is decided, when it is
taken in and when it is handed to an app, by that cut
(`crates/core/tilo-peer-state/src/state/authority.rs::written_as`); a replica that knows a
removal and not its cut holds such changes undecided; and the host writes the cut of a
removal that was written before cuts were kept the next time it opens the workspace. Held by
`crates/core/tilo-peer-state/src/state/removal_tests.rs::removing_a_device_takes_its_future_and_keeps_its_persons_past`
(history for each reason; a device that keeps writing, dates its writes back, sends an old one
again or signs a new compaction under a number it used; a cut nobody lowers or erases) and by the
five scenarios named above.

**Not built.** The moment a person names for a stolen or compromised device, and the mark on what
it wrote after it. Every change at or below the cut is plain history today, whatever the reason.

**Residual.** The cut fixes where a removed device's history ends in each document, not what that
history says. A holder that has the removed device's key can show a device that joins later
another change under a number below the cut; a device that holds the original refuses it. Closing
this needs the cut to name the content it keeps. And a cut holds what its writer had taken: a
write the host kept without having decided it yet (one waiting for a change it builds
on) is above the cut, so everyone refuses it afterwards, and a device that merged it before the
removal holds a change the others never take.

## P2-3b — A removed device is told so at the handshake; every other refusal says nothing

§3.4 of the design: a removed device is refused at the handshake, and told that it was removed.

**As built.** Before this entry a server closed a refused hello with nothing said. The device read
a server that was away and tried again, and a page that had not got in yet showed "Can't reach …"
for as long as it stayed open. Now a server that refuses a hello for the removal alone answers it
with that one reason, signed for that hello
(`crates/core/tilo-server-protocol/src/auth.rs::HelloRefusal::said_of`, written by
`say_refusal` in the server's own `handshake.rs`). The device checks it as it
checks that server's acknowledgement and stops with `device-revoked`
(`crates/core/tilo-server-session/src/client/handshake.rs::refusal`), and its page says "This
browser was removed from your devices". A device built before reads the refusal as it did, and a
server built before sends none, which reads as it did too. Held by
`crates/core/session-client/tests/carriers.rs::a_removed_device_is_told_that_it_was_removed`
(a real server, a page removed as Settings removes it, over each carrier),
that handshake's own tests (`a_removed_device_is_told_so_before_its_hello_is_closed`,
`a_hello_refused_for_anything_else_is_closed_with_nothing_said`,
`a_removed_device_at_an_entry_is_told_only_once_it_proved_its_key`,
`a_refusal_that_says_why_is_held_until_its_device_let_go_of_the_stream`), and
`crates/core/tilo-server-protocol/src/auth.rs::tests::a_refusal_says_why_only_where_the_refusal_already_tells`.

**Since built.** `HelloRefusal` (`crates/core/tilo-server-protocol/src/auth.rs`) now also says
`CertificateRejected` and `NotAdmitted`. The paragraph below describes the source before that.

**Not built (at the time).** Every other refusal at the handshake is still closed with nothing said: a person
the server no longer admits, and a certificate that expired or does not verify. Such a device
reads a server that is away until it was refused three times in a row, and a page that has not got
in yet says "Can't reach …" meanwhile.

**Residual.** Outside a workspace's entry the reason is said to whoever shows the removed device's
certificate where its person is admitted, before any proof of its key. The refusal alone already
told them as much, since nothing else refuses that certificate there.

## P2-3c — A withdrawn delegation's work is kept by its cut; what a copy took before it heard of the withdrawal stays

**Subject removed, 2026-12-03.** `work_delegation.rs`, `state/work_delegations.rs` and
`withdrawal_base_tests.rs` no longer exist; nothing in the source names a `WorkDelegation`. An
agent's standing is withdrawn in `crates/core/tilo-peer-state/src/standing.rs`, which this
reconciliation did not audit against the gap below. The entry is kept as written.

A member lets a server take their work in a workspace by a delegation their own device signs, and
takes it back by a withdrawal (`crates/core/collab-types/src/work_delegation.rs`,
`crates/core/tilo-peer-state/src/state/work_delegations.rs`).

**As built.** Before this entry a write taken as kept history was decided as of the time its author
stamped, and a withdrawn delegation read live before the time its withdrawal names: a server went
on writing for a member who had taken their work back, by naming an earlier time. Now the
withdrawal carries its cut under the member's signature: what their device held of the server's
work, document by document (`HeldWork`, signed by `revoke_work_delegation`). A copy that holds a
withdrawal takes of that server's work for that member what the cut keeps, as history, and refuses
the rest, whoever hands it over and whatever time it names
(`crates/core/tilo-peer-state/src/state/authority.rs::written_as`, `withdrawal_keeping`); a
document the cut does not name keeps nothing, and a withdrawal is read live at no time. Held by
`crates/core/tilo-peer-state/src/receipt_tests.rs`:
`a_withdrawal_stops_the_servers_work_whatever_time_a_write_names`,
`copies_that_hold_a_withdrawal_end_alike_whatever_order_they_met_it_in`,
`a_document_the_withdrawal_names_no_cut_for_takes_nothing_of_the_server`,
`a_withdrawal_is_read_live_at_no_time` and
`only_a_device_of_the_member_signs_the_cut_of_their_withdrawal`, and by
`crates/core/collab-types/src/work_delegation.rs`:
`work_delegation::tests::a_withdrawal_keeps_what_its_cut_names_and_nothing_else`.

**Not built.** The taking out. What a copy took of the server's work before the withdrawal reached
it, it keeps: that copy ends with another document than a copy that held the withdrawal when the
same work came. No test on main holds either way of closing it.

**Residual.** The cut names how far a document's work is kept, by its number, not what that work
says (read, not shown by a test). Where two members delegated to one server, a withdrawn form
decides only where no live form stands for that server (as before this entry). No program signs a
first delegation today: every call of `WorkDelegation::sign` is test code, and where a member
delegated nothing their command to take work back writes nothing, so no copy comes to hold a
withdrawal by a program of ours; a member who signs one with a tool of their own can.

**A copy behind the host's base.** A copy whose device may not write the workspace's document,
a viewer's, refuses a base from the host that lacks a withdrawal it has and stays on the
workspace document it kept, and nothing tells its person. Such a copy knows of governance it does
not hold.
From that refusal on it takes in no write on the roles and grants of the document it kept: what
they would admit is held, the way a write under governance not yet held is, and the base the copy
takes later decides it
(`crates/core/tilo-peer-state/src/state/authority.rs::behind_its_governor`,
`authorize_document`); what they refuse stays refused, the withdrawn server's work with it. Held by
`crates/core/tilo-peer-state/src/withdrawal_base_tests.rs`:
`a_copy_that_refused_its_governors_base_refuses_the_write_of_a_member_the_governor_demoted`,
`a_copy_that_refused_its_governors_base_refuses_the_write_of_a_member_the_governor_removed`,
`a_copy_that_refused_its_governors_base_refuses_the_use_of_a_grant_the_governor_revoked`,
`a_base_the_copy_takes_later_decides_the_writes_it_held` and
`a_copy_that_refused_no_base_holds_nothing_it_takes_in`. Two limits. The copy's memory of the
refusal is not in its durable state, which does keep the held writes: after a restart, a held write
that comes again before the copy's host hands it the base again is decided on the roles the
copy holds; once the base is handed to it and refused again, the copy holds again. And a member's
batch to the workspace's own document on the old base is still decided by the old roles on that
copy. The held writes wait where every held write waits, under that queue's bounds
(`crates/core/tilo-peer-state/src/state/held.rs`).

## P2-4 — Egress documentation describes a weaker mechanism than the code implements

`docs/app-model/sandbox.md:162-172` describes DNS-layer filtering that direct-IP connections bypass.
The code has no DNS proxy — `dns-only` resolves to `EgressDecision::Blocked`
(`crates/core/launcher/src/egress_proxy.rs:241`) and address literals arrive as
`Destination::Addr` and are matched as literals, pinned by the test
`an_address_literal_never_matches_a_hostname_grant` (`egress_proxy.rs:1112`).

The code is correct; the document is stale. Recorded because a stale doc describing a weaker
mechanism is how a strong one gets "simplified" later.

**Resolved.** The sandbox document this described has been replaced: `docs/app-model/ush.md`
("The network") says an address cannot be granted and no address literal gets through, and
describes the DNS stub and kernel filter the `ush` guest actually runs. In the launcher's
`egress_proxy.rs` the address-literal rejection is
asserted in `grants_narrow_but_never_widen_the_manifest_allowlist`, and the phase
`an_address_grant_is_refused_for_apps` covers the grant path; `off` and `dns-only` resolve to
`EgressDecision::Blocked`. The test passes on 2026-12-04.

## P2-5 — `tilo-security-audit` cannot fail

`os/usr/libexec/tilo-security-audit` exits 0 unconditionally (`:5`, `:86`) and the unit sets
`SuccessExitStatus=0 1`. It reports; it never checks a boot. Its image-signing check greps
`policy.json` for the string `sigstoreSigned` (`:63-67`) rather than verifying anything.

**Resolved.** Required-invariant failures now accumulate and return a non-zero
health result. The unit is wanted rather than required, and it no longer lists
a non-zero status as success, so this remains diagnostic and cannot strand the
user during boot, but system health, logs and agents can no longer mistake a
failed audit for success. The image-policy check requires the Tilo registry
scope, a `sigstoreSigned` rule, the pinned key path and the installed non-empty
verification key instead of accepting one unrelated string. Held by
`os/tests/kernel_hardening_invariants.sh`, which passes here on 2026-12-04.

**Residual, resolved.** The image-policy check was three independent `grep -F` matches over
`policy.json`, not a parse, so a signed `code.tilo.so/tilo/tilo` or
`registry.tilo.so/tilo/linux-guest` entry would have satisfied it while the
`registry.tilo.so/tilo/tilo` scope itself accepted anything. The audit now runs
the checker compiled from `crates/os/image-policy-check` and installed at
`/usr/libexec/tilo-image-policy-check`, which parses the policy and passes only when
`registry.tilo.so/tilo/tilo` and `code.tilo.so/tilo/tilo` each hold nothing but `sigstoreSigned`
requirements on `/usr/share/tilo/cosign.pub` with a repository-bound `signedIdentity`, and every
more specific scope under either Tilo namespace is that or `reject`. An unreadable, malformed or
duplicate-keyed policy fails. (Since P2-6 the requirement is the transparency-logged release
signature, from the pinned key or through the release root, and the default is `reject`; the
invariant's weakened copies changed with it.) `os/tests/kernel_hardening_invariants.sh` runs it against the
shipped policy and eighteen weakened copies (each Tilo scope accepting anything, another key,
`signedBy`, a remapped identity, extra key material, a tag override, a removed scope, a removed
linux-guest or development scope that leaves it to the permissive default, a permissive
namespace scope, malformed JSON, a duplicate scope, a missing file), every one of which must
fail. Separately, the audit's mem-init check required the kernel to report
`heap free:on` and so warned on every correct boot once `init_on_free` left the kernel
arguments; it now requires `alloc:on`, and `os/tests/kernel_hardening_invariants.sh` refuses the
old pattern.

## P2-6 — `insecureAcceptAnything` is the container policy default

`os/etc/containers/policy.json:2-4`. Signature enforcement covers the official Tilo
repositories only; every other image reference is unverified by the policy.

**Resolved.** The default is `reject`. `tools/signing/release_trust.py` generates the
policy, and each reference it admits says why: the OS and linux-guest repositories require a
transparency-logged release signature (the release key until the root ceremony, then an
operational certificate chaining to the offline release root, `keys/README.md`); the `tilo-vm`,
`tilo-ci` and `tilo-dev` repositories are refused by name; the public registries a person pulls
from by choice (Docker Hub, Quay, GHCR, GCR, MCR, ECR Public, Fedora, Red Hat, GitLab) are
admitted by that exact name for the Containers app, distrobox and `tinker base add`, so a grep
still finds `insecureAcceptAnything` there and nowhere else except the installer's own
install-source policy (`os/dev/disk-image.sh`), which admits the one repository being installed on
that run; and the local transports
(`containers-storage`, `dir`, `docker-archive`, `oci`, `oci-archive`) are admitted because they
fetch nothing, which keeps the installer's `containers-storage` handoff and the local-model
`podman load` working. Rootless podman reads `~/.config/containers/policy.json` first, so a
person adds another registry for their own pulls there; the system's update path never reads it.
The operator-built host image updates from local storage
(`bootc switch --transport containers-storage localhost/tilo-host`). `tilo-image-policy-check`
fails the boot audit for any other admitted reference, a permissive default, or a missing
transparency-log requirement; `os/tests/test_container_signature_policy.py` holds the shipped
policy to the generator, and `os/tests/release_trust_chain_native.py` runs it through skopeo.

## P1-10 — The filesystem daemon's SELinux domain is permissive

`os/usr/share/tilo/selinux/tilo-base.cil` declares `tilo_fs_t` and then
`(typepermissive tilo_fs_t)`: "log-but-allow everything tilo_fs_t does while the enforcing
allow-set is being established from real AVCs". The design puts the filesystem daemon in trust
tier T0, whose boundary includes mandatory access control ([architecture.md](architecture.md)
§2.3), but today the root FUSE daemon's domain only logs denials. Its systemd sandboxing (checked
by `os/tests/kernel_hardening_invariants.sh`) still applies; the MAC layer does not.

**Fix direction:** collect the AVCs from a booted image under real workloads, write the
enforcing allow-set, drop `typepermissive`, and add an invariant that fails while the domain is
permissive.

**Resolved.** `tilo-base.cil` no longer makes `tilo_fs_t` permissive; its allow-set names each
type fs uses, grouped by subsystem with the reason for each rule.
`os/tests/kernel_hardening_invariants.sh` ("root FUSE daemon SELinux domain enforces with named
types") fails if a `typepermissive` returns, if the FUSE device grant disappears, or if a rule
grants `tilo_fs_t` a whole attribute, an unconfined domain or every permission of a class.
Receipt: on a dev VM (image `tilo-vm:main-f4c9380-ci`, aarch64) with fs.service running under a
certified device identity, the AVCs were collected with the domain permissive and dontaudit rules
disabled, then this module was loaded and the same workload re-run enforcing: mounting
`/var/workspace`, file create/write/append/rename/copy/truncate/chmod/xattr/delete as two local
accounts, a 5 MB content round trip, the storage socket's snapshot and eviction requests, Iroh
waking (relays, net report, DNS), a stop and start, and the native backend's probes on a Btrfs
store volume. No `tilo_fs_t` denial was logged and every operation matched the permissive run.
Peer sync with a second device was not part of that run. The shipped kernel has no fanotify, so
the native backend itself cannot start there (fs serves FUSE); its own rules will come from
AVCs on a kernel that has it.

## P1-11 — A Read Deny inside a workspace does not withhold keys

Workspace grants can deny Read on an app, a record or a pattern of records, and every per-record
read path honours it (`StatePeer::check_document_read`). Keys do not: a workspace has one MLS
group, and every device of its members holds the keys of every record in it
(`docs/architecture/workspace.md`, "Read permission is not a key boundary"). Against a member's own
modified client the workspace is the confidentiality boundary. This is the design: content that
must stay hidden from a member belongs in another workspace or in a person's personal resources.

**Files of the workspace's folder withhold keys.** When the policy changes who reads a file after
it is made, a device of someone who may grant moves the file, keeping its id, into a chunk of the
tree sealed to its new readers (`collab_types::tree_placement`): the tree's own record places it
there, the chunk it left deletes its entry, and every later change is sealed under that reader
set's key group, whose keys a person it leaves out never holds. Receivers refuse a placement by
someone who may not grant, a placement into a chunk whose readers are not the file's, and any
later write of the file into the chunk it left, which is what a build that does not know the move
writes. Held by `tilo-peer-state` `admission_tests::file_denies::placements` and `tilo-fs`
`namespace::placing_tests`. What this does not do:

- A member left out keeps whatever they had already seen of the file: its name, its content up to
  the move, and the history the chunk it left held.
- The tree's own record, which every member reads, holds the placements, so a member left out
  can tell that some node id moved, and when, though not its name, content or folder.
- Until a device of someone who may grant moves the file, it stays where it was.

## P2-7 — `sudo` and polkit ship in the image although the design brokers every privileged operation

[architecture.md](architecture.md) §4.6 says "No `sudo`, no `pkexec`, no general-purpose
escalation". The image's package allowlist keeps `sudo` (`os/scripts/verify-runtime-crypto-packages.sh`)
and installs polkit (`os/Containerfile`). Recorded as the gap between the design and this build,
not as an exploitable path: who may use either is decided by the image's account and polkit
configuration, which this entry does not assess.

**Still open, read 2026-12-03.** Beyond the package, `sudo` is a path the image uses: the
installer re-executes itself through `sudo -n` under a live-medium sudoers drop-in
(`os/usr/libexec/tilo-install`, `os/usr/share/tilo/installer-sudoers`), and `tilo-power`,
`tilo-firstboot-user`, `tilo-recovery` and `tilo-deployment` name it too. Removing it means
moving each to a polkit action or a transient system unit (the installer already runs its
privileged work in one), then dropping `sudo` from the allowlist; it needs an image build and
an install proof, so it is not done in source alone.

## P2-8 — Hardware shadow stacks are an x86-64 property only

[architecture.md](architecture.md) lists hardware shadow stacks in the image-wide Tier 0.
`os/kernel/config-fragments/x86_64.config` enables `X86_USER_SHADOW_STACK` and `X86_KERNEL_IBT`;
`aarch64.config` says ARM pointer authentication and BTI are not equivalents and makes no such
guarantee. ARM64 builds therefore lack this layer.

**Still open, read 2026-12-03.** ARM's Guarded Control Stack (`CONFIG_ARM64_GCS`, Linux 6.13 and
later, with glibc support) is the counterpart. Enabling it needs the fragment, a line in
`os/tests/kernel_hardening_invariants.sh`, and a kernel build that proves the symbol resolves.

## P1-12 — A filesystem grant covering the home directory reaches Tilo's private stores

`crates/core/launcher/src/capabilities.rs`, `is_bindable_path`. A granted path is bound and
allowed by Landlock with no filter beyond absolute-and-not-`/`, and Landlock cannot carve a hole
beneath an allowed directory. An app granted `$HOME` or `~/.config` therefore reads, as the same
uid, the identity store's fallback secrets (`~/.config/tilo/identity/secrets/*.key`, the person's
root secret when no keyring answered at provisioning), any secret-vault `vault.key`, and with a
writable grant can rewrite `trusted-attestors.toml` and `revoked-keys.toml`. Nothing is exposed
without such a grant ([identity-security.md](../identity-security.md)).

**Fix direction:** mask these paths in the mount namespace after the grant's bind (a tmpfs over
the directories, `/dev/null` over the files), on both launcher pipelines.

**Resolved in source.** `CapabilityPlan::for_app` confines every plan against
`private_store_roots()` (`$XDG_CONFIG_HOME/tilo`, `$HOME/.config/tilo`, `$TILO_SECRETS_DIR`): a
grant at or inside one is refused; a grant containing one keeps its bind and the whole directory is
covered by an empty read-only tmpfs after every grant (`sandbox::push_capability_binds`, shared by
both pipelines, and the Windows capsule planner). Masking alone would leave a writable grant able
to rename `~/.config` aside and plant new trust files at the old path, so each directory between a
writable grant and the store is bound onto itself (a mount point cannot be renamed or removed), and
a writable grant holding a symlink on the store's route is bound read-only. Held by
`workspace_confinement::a_home_grant_never_reaches_tilos_private_configuration` (live bwrap and
Landlock: unreadable secret and vault key, unwritable trust files, unmovable `~/.config`, Documents
grant unchanged; passes on 2026-12-04) and the plan/argv tests in `capabilities.rs` and
`sandbox.rs`. The macOS Seatbelt
profile confines the same plan (`launcher_macos::policy::SeatbeltPolicy::resolve`) and, after every
grant and the chooser's picked-path extension, denies each store outright and every write to each
directory and symlink its path resolves through, spelled as the disk spells it, so nothing can
rename an ancestor aside (`SeatbeltPolicy::hidden`/`pinned`). Held by the live `sandbox-exec`
launches in `crates/core/launcher-macos/tests/seatbelt_launch.rs`
(`a_home_grant_never_reaches_tilos_private_stores` and its symlink and sibling-grant cases).

The Settings app's own bind of the store is not a grant, and it used to bind the whole
`$XDG_CONFIG_HOME/tilo` read-write so Settings could replace `settings.json` by rename. It is now
narrowed (`appdir::SESSION_SETTINGS_BINDS`, `run::splice_session_settings`): the settings are
resources of the workspace, which Settings sets through its collaboration channel, and Settings is
given only the account stores it is the owner of (`accounts/`, with their vault) and, read-only,
`state.json`. The identity store (records, fallback root secrets, the active
selector, device fleets), the trust and revocation lists, the app registries, the session's
settings records and anything added to the root later stay out. Settings lists, activates,
removes and protects identities, lists and revokes devices and removes home servers through the
daemon's `tilo.device` actions (`devices#identities` and the rest), which sign with the root key in the
daemon. Held by
`workspace_confinement::settings_reaches_only_its_own_parts_of_the_session_configuration`. A
read-only file bind holds the inode it found, so the Permissions pane shows the workspace tree as of the
launch.

## P2-9 — The per-launch identity broker loads the root secret and never uses it

`crates/core/launcher/src/run.rs`, `start_identity_broker`. Every authored launch loads the
selected record *with* its secret (`load_for_launch`, a Secret Service round
trip or a read of the fallback file) into a broker thread that refuses `sign` for every record
it can be given (`SigningIdentity::signs_with_root_key` is true whenever `device_certificate` is
`None`, which every launcher-built identity is). The secret sits in launcher memory for the app's
lifetime for nothing; app signatures come from the identity service.

**Fix direction:** serve fd 15 from `tilo_identity::store::load_metadata_from_path`, which validates
the record without contacting the secret provider.

**Resolved in source.** `start_identity_broker` reads a store record through
`load_metadata_for_launch` (an explicit debug record through
`load_metadata_from_path`) and serves it with `tilo_identity::broker::serve_metadata`, which
answers metadata and refuses every `sign` with the same bytes. Neither contacts the secret
provider; an unsecured store record still fails the launch, as does one naming a provider this
session cannot resolve. The secret-loading `load_for_launch`, the identity-backed `broker::serve`
and its dead local-signing arm are gone. Held by
`crates/core/launcher/src/run.rs::identity_resolution_tests::a_launch_never_reads_the_identity_secret`
(the secret is deleted from its provider before the launch),
`crates/core/tilo-identity/src/store/unix.rs::tests::a_launch_reads_public_fields_without_the_secret_provider`
and `crates/core/tilo-identity/src/broker.rs::tests::broker_answers_metadata_and_refuses_every_sign_over_pinned_bounded_frames`.

---

## P1-13 — The boot sign-in screen has no screen reader and no touch

`os/usr/share/plymouth/themes/tilo/tilo.script` ("Sign-in"), driven by
`crates/os/boot-signin`. On a machine whose system volume does not open by
itself, the first screen is the sign-in screen in the initramfs
([sign-in.md](sign-in.md) §3.2). Plymouth draws it: it lays out the person's name, the field
for their secret, the message line and the other ways in like the login screen, but
Plymouth has no accessibility interface, no speech and no pointer or touch input. A
blind person hears nothing at that screen, and a tablet without a keyboard cannot
enter anything there. Every function of the screen is reachable by keyboard (Tab and
the arrow keys to pick a person, Enter to choose, Enter on an empty field for the other
ways in), and the same choices are offered on a serial console through systemd's
password agents, so the gap is speech and touch, not keyboard reach. AGENTS.md
requires parity for assistive technology on every surface; this one does not have
it. Sign-in.md §10 lists it as still to establish.

**Closing it:** [sign-in.md](sign-in.md) §3.4 replaces the Plymouth layout with
the greeter itself. It runs as an unprivileged child of `tilo-boot-signin` and
draws with the CPU rasterizer onto KMS. libinput gives it touch, and it shows its
on-screen keyboard. The toolkit's own screen reader speaks through `tilo-tts`. A
`tilo-comforts` header token carries the device's sign-in comforts, and Ctrl +
Super + Enter or both volume keys turn speech on. The initramfs size and the time
to first frame are guarded.

**Status in source:** the Plymouth sign-in layout this describes is removed. The
sign-in screen in the initramfs is the greeter in boot mode
(`crates/os/boot-signin/src/greeter.rs`, `os/usr/lib/dracut/modules.d/94tilo-greeter`).
When it can't start, `crates/os/boot-signin/src/screen.rs` ends Plymouth and
asks through systemd's console password agent.

---

## P2-10 — Plymouth keeps every secret it relays until it quits

Plymouth's daemon appends every answer to a password request to an in-memory list
(`cached_passwords` in its boot server) and returns the whole list to any root client
that asks for cached passwords. That includes the boot sign-in secret
`tilo-boot-signin` asks through systemd's agents, the rollback PIN and the disk
passphrase. The list lives until plymouthd exits, which on a booted system is when
`plymouth-quit.service` runs as the login screen starts. A compromise of the running
system in that window (the pre-sign-in exposure of [sign-in.md](sign-in.md) §6.1)
can read the secret instead of only guessing it against the TPM. No client option
turns the caching off. Closing it means asking the secret without Plymouth's password
request: the greeter in the initramfs of P1-13 does, as would reading the keyboard
in `tilo-boot-signin` while Plymouth only draws.

**Status in source:** the boot sign-in secret no longer reaches Plymouth. The greeter
takes it over its socket, and the console fallback ends Plymouth before it asks. The
rollback PIN, the disk passphrase and the questions `tilo-boot-signin other-ways`
carries after "Can't sign in" still go through Plymouth's password request.

---

## P1-14 — Every signature is Ed25519 alone

[architecture.md](architecture.md) §2.4 says a signature that grants authority is Ed25519 and
ML-DSA-65 together. As built, every one is Ed25519 alone: the person's root and its statements
(`crates/core/tilo-user-identity`), device certificates (`DeviceCert`, `cert.rs`, a 32-byte
`device_public_key` and a 64-byte `signature`), signed ops and governance frames
(`crates/core/collab-types`), MLS leaf credentials (`crates/core/key-group/src/crypto.rs`) and
`.tapp` publisher roots (`crates/core/tilo-app-package/src/signed.rs`, a fixed 205-byte root).
A quantum computer that breaks Ed25519 can forge any of them once it exists.

Unlike encryption, a signature is not exposed by being recorded today: a forgery needs the
quantum computer at the time it is checked. That is why the key exchanges were moved first. The
fix is one change to the identity spine, since every other signature hangs off a root or device
key: each key gains an ML-DSA-65 half (derived from the same seed under its own label, so a device
keeps one secret), certificates carry both public keys, and every signer and verifier requires
both signatures. The browser's root (`crates/core/tilo-browser-runtime/src/root_identity.rs`)
holds its key in WebCrypto, which has no ML-DSA, and needs the half in WASM.

**Primitive built, 2026-12-04; no signer or verifier uses it yet.** `tilo_seal::sign` makes a
`HybridSigningKey` from the 32-byte seed a key already is: the Ed25519 key of that seed, and an
ML-DSA-65 key from `blake3::derive_key` of it under its own label. Both halves sign the message
behind one domain prefix, so neither half verifies outside the pair, and
`HybridPublicKey::verify` requires both (Ed25519 strictly). `HybridPublicKey::name` is a 32-byte
commitment to both halves. Held by `sign::tests::a_hybrid_signature_needs_both_halves_from_one_seed`.
Measured in a release build on one x86-64 core: signing takes 400 µs (Ed25519 alone: 13 µs),
verifying 145 µs, and deriving the ML-DSA key from a seed 171 µs. A signature is 3,373 bytes and a
public key 1,984.

**What closing it takes.** Four changes:

1. *A pinned name must commit to the ML-DSA half.* A person is named by their root's Ed25519
   key wherever something pins them (workspace membership and authority, a server's accounts,
   about 340 comparisons in production code). If a certificate carried the root's ML-DSA key
   beside that name, a forger who breaks Ed25519 would put their own ML-DSA key there and sign
   with it. So a person's name becomes the root's `HybridPublicKey::name`, and every statement
   the root signs carries both of its public keys. Every pin then holds the ML-DSA half without
   changing shape. A device keeps its Ed25519 key as its name, because the transport
   authenticates it and peers dial it; its ML-DSA and X-Wing keys are read only from a certificate
   its root signed.
2. *A device's signature is checked with the key its certificate names.* The code that decides a
   signer's authority already resolves its certificate. `verify_op` and the other device-signature
   checks take the author's ML-DSA key from it. Every signed op then grows by 3,309 bytes, which
   makes a typical edit about thirty times larger on the wire and in history, and costs about
   400 µs more to sign.
3. *Formats.* The device certificate (a new binary layout: both public keys of the device and the
   root, the device's X-Wing key, a hybrid signature; about 8.5 KB, twice that with an issuer),
   `SignedOp`, governance frames, revocations, root statements, and the `.tapp` signed root
   (`SIGNED_ROOT_LEN` 205 bytes today). MLS ciphersuites sign with Ed25519 alone and none
   OpenMLS offers has ML-DSA, so a commit or key package counts only inside the hybrid-signed
   governance frame that carries it, and a leaf's credential carries its device certificate.
4. *The browser.* A page's root and device keys are non-extractable WebCrypto Ed25519 keys and
   WebCrypto has no ML-DSA, so the page keeps the ML-DSA seed wrapped under a non-extractable
   WebCrypto AES-GCM key and signs that half with `tilo_seal::sign` in WASM.

About 395 places build a `DeviceCert` and 516 compute a root's name from its Ed25519 key, most
of them tests; the change reaches every crate that signs or verifies.

## P2-11 — A box addressed to a device by its identity key is X25519 alone

Every box sealed to a recipient's own public key is X-Wing (X25519 + ML-KEM-768,
`crates/platform/tilo-seal/src/hpke.rs`) except those addressed to a device known only by its
Ed25519 identity key, which a certificate names and nothing else. Those use
`crates/platform/tilo-seal/src/device_box.rs`, HPKE over the key's X25519 form: one sender's media
keys (`collab-types/src/content_keys/endpoint.rs`), text a hosted browser releases to a window
(`key-group/src/released_text.rs`), Wi-Fi passphrases shared between a person's devices
(`tilo-workspace-service/.../person_workspace/wifi.rs`) and LAN discovery probes and replies
(`endpoint-reachability/src/lan/wire.rs`). A recording of them opens to a quantum computer.
Closing it needs the certificate to carry the device's X-Wing public key, which is the same
certificate change as P1-14.

**Key built, 2026-12-04.** A device's X-Wing key now has its source:
`tilo_seal::sign::kem_secret_key` derives it from the seed the device's signing key is made from,
so the device stores nothing new (held by
`sign::tests::a_device_opens_what_is_sealed_to_the_kem_key_of_its_seed`). A sender still cannot
seal to it until the certificate carries its public key (P1-14, part 3). LAN discovery also
changes shape then: an X-Wing ciphertext is 1,120 bytes, so a probe's eight fixed slots
(`endpoint-reachability/src/lan/wire.rs`, 648 bytes of boxes today) grow to about 9.4 KB and no
longer fit one unfragmented datagram.

**What is hybrid post-quantum, as of 2026-12-03.** Recorded traffic and stored boxes below stay
closed unless both X25519 and ML-KEM-768 are broken:
`tilo_seal::hpke` (X-Wing: backups' key slots, the boot-unlock half and its release, server floor
keys, the secret-sync key); MLS (`MLS_128_MLKEM768X25519_AES256GCM_SHA384_Ed25519`, so every
workspace's content keys); and every rustls connection Tilo opens, device QUIC through iroh and
its relays included (`tilo_seal::tls`, `X25519MLKEM768` first, the classical groups behind it for
a peer that offers nothing else). Held by `tilo-seal`'s `hybrid_boxes_bind_label_aad_and_recipient`,
`keys_expand_as_x_wing_and_never_debug_secret_bytes` (the draft's vector) and
`a_tls_handshake_negotiates_the_hybrid_group`.

## Not defects, recorded to prevent regression

These are load-bearing and correct. Changing them requires understanding why they are as they are.

- `crates/desktop/session/src/` (`apply_changes`) — merges into a **copy** first, because
  *"a check that runs after the merge has already happened is not a check."* Whole batches are
  refused rather than partially applied.
- `crates/desktop/session/src/` (`PeerOrigin`) — `PeerOrigin` is *"named as the transport authenticated it —
  not as the message claims."*
- `crates/desktop/session/src/:1750-1753` — re-pinning workspace authority is refused, because otherwise
  *"send the guest another invite"* becomes a way to re-point them at an attacker.
- `crates/desktop/session/src/:1078-1084` — a role **is** the verb on the membership capability, not a
  separately stored field, so the two cannot drift.
- `crates/core/launcher/src/egress_proxy.rs` — egress is fail-closed: if the check cannot start the
  launch is refused, not downgraded.
- `crates/core/capabilities/src/net.rs` (`host_covers`) — `host_covers` is shared by the grant model and the
  egress proxy specifically so the two interpretations cannot diverge.
- `docs/app-model/trust.md:218` — package revocation is re-read at every launch; there is no
  "trust the install-time verification forever" cache.
