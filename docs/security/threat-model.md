# Tilo threat model and assurance boundary

Status: **as built on this branch**, 2026-09-01. This document is the security
review entry point. It separates controls we can test in software from claims
that require release infrastructure, firmware, or physical hardware evidence.
It does not claim GrapheneOS equivalence.

## Security objective

Tilo aims to keep a person's data and identity confidential, authentic and
recoverable when an app, member, network, registry, or stolen powered-off
device is hostile. Ordinary use has one boot credential: a TPM-throttled PIN on
a verified Tilo installation, or one high-entropy passphrase where TPM2 is
unavailable. Convenience must not silently select a weaker security mode.

The `Tilo Desktop installed on an existing Linux distribution` path is a clearly
labelled compatibility tier. It may associate identity with the existing Unix
account and must not create another password, but it cannot inherit Tilo's
verified boot, encrypted-home, measured-unlock, MAC, or immutable-release
guarantees. Existing identity state is never silently migrated between tiers.

## Assets and invariants

1. Person root keys and recovery material are never treated as device identity.
2. Device keys are individually certified and revocable.
3. User data at rest is unavailable without a TPM-guarded PIN or strong recovery
   credential; the recovery route remains independent of the TPM.
4. Boot-critical code, initramfs, kernel arguments and root digest are bound to
   an owner-enrolled Secure Boot key through a UKI.
5. A confirmed rollback floor cannot move backwards by restoring disk state.
6. Apps start with no authority beyond an explicit package/runtime policy.
7. Collaboration authority is scoped to a workspace, subject and action; a bearer
   invite can never grant ownership.
8. A release channel never exposes an image before signature, SBOM, provenance,
   reproducibility and boot checks complete.

Availability, metadata privacy, and recovery are explicit assets too. A design
that preserves secrecy by irrecoverably losing a user's data has failed.

## Adversaries

- A thief has a powered-off device, can remove or snapshot storage, modify the
  ESP, replace firmware, and make unlimited offline guesses.
- A malicious tapp app has attacker-chosen native code and inputs. It may exploit
  its own dependencies and probe every syscall, path, socket and inherited fd.
- A compromised legacy desktop app runs under the compatibility Linux account.
- A hostile member has a valid identity and whatever old material they
  legitimately received. They may replay, reorder, fork and forge network data.
- A network/server operator observes endpoints, timing and sizes, drops or replays
  traffic, and tries machine-in-the-middle substitution.
- A registry attacker can rewrite, delete and split-view tags and blobs but lacks
  the release signing key.
- A CI dependency or runner is malicious. A KMS/HSM operator and the protected
  release branch are separate high-value trust domains.
- A local kernel exploit has kernel authority. Sandboxing limits reachability and
  persistence opportunities; it does not survive a fully compromised kernel.
- A malicious firmware or hardware implant is in scope for detection only where
  measured/verified boot and independent attestation can observe it. Defeating a
  physical implant is not claimed.

Cryptographic assumptions are Ed25519, BLAKE3, SHA-256 and the configured disk
cipher remaining secure; random generation and implementations must also remain
sound. Side-channel resistance beyond the platform/toolchain is not claimed.
Public-key confidentiality additionally rests on X25519 *or* ML-KEM-768: sealed
boxes (`tilo-seal::hpke`, X-Wing), MLS content keys and every rustls connection
(`X25519MLKEM768`) hold unless both fall. Signatures rest on Ed25519 alone, and
boxes addressed to a device by its identity key on X25519 alone
([defects.md](defects.md) P1-14, P2-11).

## Trust boundaries

```text
firmware + owner db key
  -> signed UKI (stub, kernel, initramfs, cmdline, root digest, generation)
    -> kernel / LSM / composefs / system services
      -> Tilo brokers and compositor
        -> Landlock + namespaces + seccomp tapp process

person root -> device certificate -> transport key -> signed collaboration op

source + pinned inputs -> two builds -> boot check -> candidate digest
  -> KMS signature + SBOM + SLSA + transparency log -> release channel
```

Crossing inward requires evidence; a name, UID, registry tag, server connection,
or locally cached role is not evidence by itself.

## Abuse-case analysis and current controls

| Attack | Required control and current evidence | Residual risk / status |
|---|---|---|
| Offline disk theft and guessing | LUKS with an independent recovery key. Verified TPM2 installs bind a short PIN to release-authorized PCR11 measurements and the device's direct PCR7 state; every missing or changed prerequisite falls back to requiring a strong ordinary passphrase, never PCR7-only enrollment. | DMA/cold-boot attacks against a running device remain. |
| Evil-maid ESP/initramfs/cmdline change | Owner-enrolled Secure Boot; signed UKI embeds initramfs, command line, os-release, root digest and generation. Preflight verifies every section and signature. | Firmware UI and key-enrollment correctness vary by device and need a hardware matrix. |
| Root filesystem replacement | Composefs/fs-verity root digest is sealed into the UKI command line. Release VM checks the installed image contract. | Kernel/composefs vulnerabilities remain trusted-computing-base defects. |
| OS downgrade by disk snapshot | Per-generation LUKS secrets require a TPM NV monotonic floor; confirmation advances only after health, retains a bounded recovery window, and proves another unlock route before deleting a slot. Emulator tests restore old LUKS headers adversarially. | An old image may execute before unlock refusal; this is weaker than bootloader-enforced Android rollback indexes. Physical TPM validation is outstanding. |
| Registry adds a fake `genN` | Generation resolver requires a release signature and SLSA generation match; history must be dense and signed `latest` must equal the highest generation. Promotion additionally requires a digest/generation/source-bound freshness attestation lasting at most seven days. | The freshness statement is initially signed by the release trust domain. A registry can freeze a *new* machine on an older complete view until clients require independent approval signatures; installed devices retain their TPM floor. |
| Release key theft | CI accepts only a non-exportable KMS/HSM URI; no file or environment private key. Candidate is digest addressed and signed after boot verification. | KMS policy, workload identity, quorum, audit alerts and disaster recovery are deployment obligations, not proven by this repository. |
| Compromised action/dependency | OS-release actions and OS/base/RPM/kernel inputs are immutable digest/commit pinned; SLSA records inputs. | A malicious pinned input is still malicious. Dependency review and builder diversity remain necessary. |
| Non-reproducible or tampered release | A second no-cache OS build must have the same OCI manifest before publication. If installation adds the deterministic UKI reseal layer, the check independently applies it and compares the final publishable manifests too. SBOM and SLSA attestations bind that digest. | Both invocations currently share one runner/operator/toolchain. This detects nondeterminism, not a trusting-trust compiler or runner compromise. Independent builders are required for a stronger claim. |
| Malicious tapp reads host files | Every tapp launch path requires fully enforced Landlock V5, including device-ioctl control. The shim closes every ambient descriptor except explicitly connected brokers. Seccomp denies namespace creation plus kernel administration, fault injection and process-introspection surfaces; core dumps are disabled and descriptor counts bounded. Two image-granted exceptions exist. Packages the image lists in `/usr/lib/tilo/web-engine-entitled.conf` (the browser) get the `tilo-web-engine` profile, which permits user, PID and network namespaces and `chroot` for Chromium's renderer sandbox; mount, `pivot_root`, `setns` and every other namespace kind stay refused. On an image that declares itself provider-sandboxed (`/etc/tilo/provider-sandbox.toml`, root-owned), first-party apps from the root-owned system store run without Landlock, because the hosting VM is the boundary; bubblewrap, seccomp and the network namespace still apply, and user-installed apps still require full Landlock (`crates/core/launcher/src/provider_sandbox.rs`). | The web-engine entitlement adds the kernel surface reachable through unprivileged user namespaces to the entitled packages. ABI 6 socket/signal scoping awaits a Tilo kernel that reports the applicable Landlock errata without making enforcement status ambiguous. Landlock and seccomp are not a complete sandbox; kernel bugs, permitted-path parser exploits, permitted device ioctls and covert channels need continuing review. |
| Malicious tapp gets network access | Network is absent unless explicitly granted by package/runtime policy and enforced by the namespace/broker boundary. | Broker bugs and confused-deputy paths are in scope for fuzzing and integration tests. |
| Package/manifest parser exploit | Signed root and semantic manifest validators have coverage-guided fuzz targets with bounded hostile input; daily CI preserves regressions. | Fuzzing proves neither completeness nor memory safety in native dependencies. Corpus quality and sanitizer coverage must be monitored. |
| Stolen invite link | Ordinary Tilo invite UI requires a pasted person identity key and signs that key, role, name, workspace and expiry. Redemption requires a certified device for that person. Pending state stores only a BLAKE3 digest at mode 0600. | Compatibility APIs can still mint bearer invites for the Tilo Desktop/legacy tier. Treat those links as credentials and never present that path as hardened Tilo. |
| Invite replay or restart race | Admission is single-use and atomically consumed from a durable list; invalid/duplicate list data fails closed. Administrators can revoke by digest. | Authority-offline admission is not complete: a host cannot safely invent durable governance without a verifiable admission proof. |
| Member self-promotes or writes outside role | Workspace governance, live certified identity, role/action checks and authority-pinned document merge reject local or remote capability widening. Every record of a workspace is sealed under the workspace's one MLS group, its ciphertext bound to the record's artifact. Read permission inside a workspace is not a key boundary: a grant may hide a resource in the UI, but every device holding the workspace's keys can open every record. Signed MLS governance frames bind the workspace, live membership revision, host, epoch and hash-chain head; the broker-internal handle-only authority transaction journals exact Welcome/commit recipients and applies workspace admission/revocation with idempotent crash recovery. For MLS endpoint state, production startup installs the Secret Service provider and fails closed if it is unavailable (MLS stays off); a sealed owner-only file store replaces it only when `TILO_SECRETS_DIR` is set explicitly, for headless machines. Identity signing secrets differ: they fall back automatically to an owner-only private file when the Secret Service does not answer ([identity-security.md](../identity-security.md)). | Recovery and member/device provisioning UX still require product-level ceremony and testing. |
| Accidental/hostile ownership transfer | Invite and generic role controls exclude the owner: the action policy refuses a membership op that hands out the owner's role, so ownership cannot be taken through the people surface, a search action or an agent. The owner is structural: it is set when the workspace is made and is never handed out or taken away. Co-owners are administrators instead: the owner, the person a host keeps the workspace for and its administrators make them, by direct grant or by an administrator's invitation, which every admitting member checks against whom it carries the making of; only the owner and that person unmake them. | A workspace cannot change hands through Tilo yet; a person who needs another owner makes a new workspace and invites them into it. |
| Revoked device reconnects | Root-signed device revocation is checked when projecting peer identity and permissions. What a workspace had taken of the device when its removal was written into the governance stays valid by its place in each document (the removal's cut, architecture.md 3.4); everything else it signs is refused, whoever hands it over and whatever time it claims. At the handshake the device is told that it was removed, by the server it dialled and under that server's signature for that hello, and nothing else. A holder that takes a revocation in ends every live link the key holds there at once (each workspace's device link, its agent runs, and the daemon's MCP and action connections, told why), so it receives nothing written after the revocation, and its reconnect is refused. | Revocation freshness while all honest authorities are offline, and already-disclosed content, cannot be recovered cryptographically. The cut fixes where a removed device's history ends, not what it says: a holder that has the removed device's key can show a device that joins later another change under a number below the cut. The stated reason confirms a removal to whoever shows the removed device's certificate where its person is admitted; the refusal alone already told them. |
| Relay reads workspace content | For a route with an installed MLS endpoint, mutation payloads are encrypted before outer signing; brokers/relays validate clear signed metadata and fan out ciphertext without keys. Complete OpenMLS endpoint state has a Secret Service-key-sealed atomic restart format. The document store fsyncs encrypted compaction snapshots before minting a route-bound receipt; the authority transaction registers the journal whose migration check rejects plaintext after acknowledgement. | Endpoint/timing/volume metadata and traffic analysis remain visible. A route is explicitly plaintext until its acknowledged snapshot transaction flips the durable check, and a host reads every unsealed record in full. A node certified to own workspaces takes part in the groups of the workspaces it serves and holds their keys, so "without keys" holds only for a plain host certificate. iroh's default discovery and relays are number 0's public infrastructure, which sees endpoint ids and IP addresses. |
| Parser/resource exhaustion over network | Protocol, invite chain and identity wire formats have bounded inputs and fuzz targets; queues and roles are checked before application. | Sustained bandwidth/CPU/storage denial of service is only partially bounded. |
| Compromised Tilo Desktop-on-Linux host | Compatibility identity associates with the existing Unix account and creates no second credential. | The host distro, account, boot, disk, session and ambient apps are trusted. This tier is explicitly not a hardened Tilo installation. |
| Recovery abuse or loss | Recovery key is independent of TPM state; destructive rollback-floor/keyslot operations require proof another unlock path works. | Lost recovery material plus lost credential can mean permanent data loss; social/recovery UX needs dedicated tests. |
| Sleeping or unattended device is reopened | The compositor locks after five idle minutes by default, and the power service requests a lock on every pre-sleep notification. Explicit owner policy may disable idle locking but never the sleep lock. | A software test proves the decision and compositor path; real machines still need timing tests showing the lock is painted before firmware sleep and before post-resume content can scan out. |
| Another account on the machine reads or writes the person's files | The files service mounts `/var/workspace` for the one account named as the person's (`--native-owner`). Every request whose kernel header names another account, root and the system's service accounts included, is refused (`crates/core/fs/src/fs/fuse.rs`), and with no person named the mount answers nobody. The mount uses `default_permissions` and presents its root as the person's alone to enter, so another account is refused the way in by the kernel before anything the kernel keeps of names and attributes is shown. A write is named for the process asking (a Tilo app, a desktop program, the person); a process that is gone, or whose account the process table does not show as the person's, writes nothing. The apps the device's app host runs (`tilo-app-host@.service`, account `tilo-app`) reach the folder by its group: each of their requests by name, and each change, is named for the app by the cgroup its launch makes below the host's service, decided by that app's grant, and a process of the account no launch names reaches nothing. | A file descriptor the person's process passes to another account (over a socket, or across a setuid exec) keeps reading and writing that file, and a folder's listing through an open directory handle, because the kernel sends those requests on the handle, not as the asking account: it is the person's own delegation, as in plain Unix. A process of `tilo-app` outside an app's sandbox (the app host itself) passes the kernel's check by the group, so it is shown the attributes of a name the kernel already keeps from an earlier lookup; it opens and lists nothing. Root can take the person's account (`setfsuid`) and is not a boundary; that includes root reading the files service's store and cache on disk (`/var/lib/tilo/store`, `/var/cache/quick-fs`), which holds the person's content outside the mount. |
| Authenticator seeds copied or read by another app | Each account's seed is a code generator item in the workspace's vault, which makes each code where the seed is; the Authenticator's record names accounts and never holds a seed, and no action hands the seed out (`vault.item:<id>#code` answers only the code of this moment). | A member or agent granted the item can call for its code; a view that shows codes is left out of captures. The seed reaches no app process and no record. |

## Release decision and evidence levels

Security claims use four labels:

- **Implemented**: code and negative tests exist.
- **CI-evidenced**: an isolated CI run exercised the real artifact.
- **Hardware-evidenced**: the published image passed the documented physical
  device matrix, including adverse cases.
- **Externally reviewed**: an independent report covers the exact commit and
  configuration.

A release may not describe an implemented control as hardware-evidenced. The
release record should retain image digest, source commit, both build results,
SBOM, SLSA statement, transparency inclusion, VM boot result, fuzz/security
workflow results, and (when required) signed hardware-matrix results.

## Required negative tests

Every security check needs an adversarial case: modified UKI section, Secure Boot
off, unsigned/higher/gapped generation tag, mismatched provenance, split latest,
restored LUKS header, wrong-generation TPM prediction, partial Landlock support,
path traversal package, stolen recipient-bound invite, replayed invite,
cross-workspace revocation, unauthorized role grant and ownership transfer by a
delegated admin. “Could not observe” is failure, not skip.

## Known priority gaps

1. Add an independent signed freshness approval/checkpoint so a new install can
   detect a registry freeze or complete signed rollback view.
2. Run reproducibility on independently administered builders and publish both
   attestations, not just two invocations on one runner.
3. Complete MLS removal/rekey and authority-offline admission proofs.
4. Surface the implemented pending-invite list/revoke/expiry backend in settings,
   add first-class identity-card/QR exchange, and keep bearers out of storage.
5. Build a multi-machine adversarial campaign: three peers, host-only routing,
   concurrent edits/grants, restart, partition, revoke, reconnect and stale op.
6. Execute the TPM2/Secure Boot/PIN/firmware-update/rollback matrix on supported
   hardware; no software-only result closes this item.
7. Give the identity spine ML-DSA-65 halves, so signatures and boxes addressed
   to a device by its certificate are hybrid post-quantum too (P1-14, P2-11).
8. Reduce the trusted computing base with broker isolation, syscall/ioctl review,
   memory-safe media/rendering paths and exploit mitigations; commission external
   review and recurring red-team work.

These gaps are release-engineering inputs.
