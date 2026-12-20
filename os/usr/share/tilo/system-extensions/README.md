# Tilo system-extension contract (version 1)

Tilo is an immutable bootc/composefs image. Optional system extensions are
desired state for a future image deployment, never an in-place package-manager
transaction.

`catalog.d/` and `trust.d/` are image-owned inputs: release builds put only
pinned catalogue entries and public verification keys there. They are not
mutable configuration directories, and private signing keys must never enter
the image. `state.json` lives at `/var/lib/tilo/system-extensions/state.json`.
The extension helper (`tilo-extension`) writes it atomically as `root:root`
mode `0600`.
It verifies a manifest's Ed25519 signature, an exact base image digest,
optional exact kernel ABI/architecture, and the local artifact receipt before
an extension becomes active desired state.

There are two deliberately different activation classes:

* `local_model_runtime` is userspace-only. The constrained
  `tilo-system-extension-userspace.service` creates a runtime eligibility
  marker. The per-user `tilo-model-manager` independently validates the typed,
  signed local-model catalog and binds vLLM only to an allocated loopback
  endpoint. Its private systemd socket is present at login while the manager
  process remains demand-activated. Settings reaches it through the launcher-owned `models@1` service
  descriptor; it receives no shell command, URL, or ambient app authority.
* `kernel_module` and `gpu_driver_stack` are boot-bound. The constrained
  `tilo-system-extension-boot-stage.service` atomically creates a
  `reboot-required` marker but never touches `/boot` or loads a driver. The
  immutable deployment builder must call `ExtensionState::accepted_for` with
  the exact new deployment digest and kernel ABI before consuming it. The
  resulting deployment is rebooted and covered by ordinary Tilo boot-health and
rollback handling.

## BootPack catalogue consumer

Unprivileged code does not translate PCI IDs to a driver pack. It may ask only
for `boot-pack-recommend`; the root-owned manager reads the local PCI sysfs
facts and verifies a separate image-owned PCI recommendation catalogue signed
by its own pinned public key. Each rule requires an exact vendor/device pair;
an exact subsystem pair wins over a generic device rule, and duplicate rules
are rejected. The response contains only exact BootPack catalogue ids. Settings
or the unprivileged model manager can then enqueue only
`boot-pack-stage <catalog-id>` on the fixed request socket. The catalog id is
an identifier, not a path or image reference. The root-owned
`tilo-system-extension-manager` resolves only
`catalog.d/<catalog-id>.json` and `trust.d/<key-id>.json` from the signed base
image, verifies the manifest signature and exact running image/kernel
compatibility, and accepts only reboot-bound entries whose `artifact.source`
is a `bootc://registry/path@sha256:<digest>` reference matching the signed
artifact digest.

The staging manager repeats the PCI match, so an exact id from another machine
is not authorization to stage a pack here. The socket worker writes only that
id to a root-owned fixed queue and returns `queued`; it has no network. A
separate path-activated manager re-verifies the catalog and then runs the one
fixed operation `bootc switch --transport=registry` with that exact digest
reference. This stages an immutable deployment; it never hot-loads a driver,
runs package-manager commands, or reboots the machine. Tilo never hot-installs a
driver. The non-secret status projection reports `queued`,
`staging`, `staged`, `failed`, or
`active`, plus `activation_class: boot_pack`, the exact extension id, staging
generation, a bounded error if any, and whether a reboot is still required. On
the next boot it is recomputed from the booted deployment digest, so Tilo never
claims a staged driver is already active without evidence.

Settings presents those states as one accelerator-setup card. The model
manager asks for the root-probed recommendation again when the user chooses
setup, and stages only when exactly one signed BootPack matches. Model download
remains disabled while the BootPack is queued or staged. Once staging finishes,
Settings asks the user to restart through the normal system power UI; neither
Settings nor the model service has a restart verb. After boot, local model
setup becomes available only when the root-owned status projection says the
digest-pinned deployment is active.

`/var/lib/tilo/local-models/staging` is root-only transfer workspace.
`verified` is root-owned and group-readable by the local-model runtime; only a
verified backend may promote bytes into it. No helper in this image fetches an
artifact or interprets a manifest as a command.

## Desktop request API

Settings must not run `tilo-model-manager` with privilege or wait for its
synchronous install path. It can read the non-secret status projection at
`/run/tilo/system-extension-api/status.json` and enqueue without waiting by
writing exactly one line to the group-connectable Unix socket
`/run/tilo/system-extension-api/request.sock`, then closing the connection:

* `userspace-stage`
* `boot-stage`
* `boot-pack-recommend`
* `boot-pack-stage <catalog-id>`

The socket is `root:tilo-identity` mode `0660` inside a root-owned non-writable
directory. Its `Accept=yes` systemd service runs in the background and accepts
no other words or fields. In particular there is no `restart` request: a boot
stage only writes `reboot-required`. A future deployment composer may restart
only after it has verified and staged a BootPack from the signed catalogue
against the exact running deployment digest and kernel ABI.

## Downloaded system extensions (`sysext.d/`)

Some optional `/usr` content may not be part of the image: Tilo does not
distribute it, typically because it is patent-encumbered (the media codecs are
the first such extension). The owner turns it on with one action; the device
then downloads the bytes itself, from the publishers' own servers, and
assembles a read-only systemd-sysext from them. The bytes are as trusted as the
image, because the image decides which bytes are acceptable:

1. `sysext.d/<id>.json` is the image-owned catalogue entry. It is part of the
   sealed image, so it carries the image's own signature. It names the
   extension's parts (the systemd-sysext names it may create), the HTTPS hosts
   its artifacts may come from, and where its signed manifest is published.
   It never names a command, a script or a repository.
2. Tilo CI resolves each image's extension against the publishers'
   repositories, checks every package's upstream signature, and publishes a
   manifest that pins every artifact by URL, exact byte length and SHA-256, and
   the exact base it was resolved for. CI signs the manifest bytes with the
   extension-manifest key: a non-exportable KMS key
   (`alias/tilo-extension-manifests`) that only
   `tools/ci/publish/extension-manifests.sh publish` on main can use, separate from the OS
   release key. Its public half is
   `keys/extensions.pub`.
3. The device fetches the manifest and its detached signature, verifies the
   signature against `/usr/share/tilo/extensions.pub`, and only that key,
   before parsing anything, and then requires: the
   expected `type`, `schema` and `id`; exactly this base (OS, release,
   architecture and the base package fingerprint below); part names and
   artifact hosts allowed by the catalogue entry; and a revision no lower than
   the last one it accepted for this base. Every downloaded artifact must have
   exactly the pinned length and SHA-256. Any mismatch refuses the whole
   transaction and leaves the previous extension in place.

4. Nothing assembled earlier is trusted at boot. The sealed image keeps
   `systemd-sysext.service` masked, so nothing in `/var` is merged by itself
   (`docs/security/boot-chain.md`). Activation does it on purpose: it verifies
   each kept manifest's signature again, each kept artifact against the
   manifest, rebuilds every part from those bytes alone, refuses to merge at all
   if anything else is in the sysext search path (it then unmerges
   everything instead), and then runs `systemd-sysext refresh`. A file changed in `/var` does not survive the next
   activation; a changed artifact or manifest is not merged.

The one other entry the activation merges is the live system update's layer,
one at a time: a link in `/run/extensions` named after the layer it points at
(`tilo-live-update-<digest>-<phase>`), to a layer `tilo-extension live:*`
built under `/var/lib/tilo/live-update/layers` from the staged image it
mounted with its fs-verity digest. A layer is immutable once merged and is
removed only when no mount reads it any more
(docs/architecture/compatibility.md).

`/usr/libexec/tilo-extension` (built from `crates/os/extension-helper`)
is the only consumer. It takes exactly one
argument, `<verb>:<id>` (`install`, `remove`, `refresh`, `status`), `activate`,
or `refresh:all`, and accepts only ids that have a catalogue entry.

### Base package fingerprint

The base an extension was resolved for is identified by the SHA-256 of

    tilo.base-packages.v1\n
    <name> <epochnum>:<version>-<release>.<arch>\n   (one line per package)

over every package in the image's rpm database except `gpg-pubkey`, lines
sorted bytewise. CI computes it inside the published image; the device computes
it from its own (read-only) rpm database. Two images with the same package set
share one manifest.

### Catalogue entry

```json
{
  "schema": 1,
  "id": "media-codecs",
  "kind": "media-codecs",
  "manifest": "https://code.tilo.so/api/packages/tilo/generic/tilo-extension-media-codecs/{arch}-{base}/manifest.json",
  "hosts": ["download1.rpmfusion.org", "download.fedoraproject.org", "ciscobinary.openh264.org"],
  "parts": ["tilo-codecs", "tilo-codecs-mesa"]
}
```

`kind` is display/policy metadata for the desktop; it grants nothing. Every
artifact URL's host must be in `hosts`. A publisher's own redirect (to one of
its mirrors) is followed as long as it stays on HTTPS; the SHA-256 pin, not the
mirror, is what makes the bytes acceptable. The
signature is fetched from the manifest URL plus `.sig`. `{arch}` is the rpm
architecture (`x86_64`, `aarch64`), `{base}` the base package fingerprint.

### Signed manifest

The signature is the base64 ECDSA P-256 / SHA-256 signature over the exact
manifest bytes, as `cosign sign-blob` writes it. Verified by
`tilo-crypto verify-p256-sha256 KEY MANIFEST SIGNATURE`.

```json
{
  "type": "tilo.system-extension.sysext-manifest",
  "schema": 1,
  "id": "media-codecs",
  "revision": 20261003120000,
  "created": "2026-10-03T12:00:00Z",
  "base": {
    "os_id": "fedora",
    "version_id": "44",
    "architecture": "x86_64",
    "packages_sha256": "<64 hex>",
    "image": "registry.tilo.so/tilo/tilo@sha256:<64 hex>"
  },
  "parts": [
    {
      "name": "tilo-codecs",
      "format": "rpm",
      "state": "available",
      "message": "",
      "requires_base": {"gstreamer1": "0:1.26.5-1.fc44"},
      "artifacts": [
        {
          "package": "libavcodec-freeworld-7.1.1-2.fc44.x86_64",
          "urls": ["https://download1.rpmfusion.org/free/fedora/updates/44/x86_64/l/libavcodec-freeworld-7.1.1-2.fc44.x86_64.rpm"],
          "size": 4567890,
          "sha256": "<64 hex>",
          "publisher": "RPM Fusion",
          "license": "GPL-3.0-or-later"
        }
      ]
    },
    {
      "name": "tilo-codecs-mesa",
      "format": "rpm",
      "state": "waiting",
      "message": "Hardware H.264/HEVC is waiting for a matching Mesa build from RPM Fusion.",
      "requires_base": {"mesa-dri-drivers": "0:25.2.4-1.fc44"},
      "artifacts": []
    }
  ]
}
```

* `revision` increases with every publication for a base; a manifest is never
  changed once published (`manifest-r<revision>.json` keeps every revision,
  `manifest.json` is the newest).
* `image` is informational; `packages_sha256` is the compatibility pin.
* A part's `state` is `available` (with artifacts), `waiting` (no compatible
  upstream build yet, with a `message`) or `unsupported` (never on this base).
* `format: rpm` is the only assembly format: only `/usr` from each payload is
  used, RPM scriptlets never run, set-id bits are dropped, and a private
  library directory a package registers in `/etc/ld.so.conf.d` is moved to the
  base's own library path (an extension cannot change `/etc`).
* `requires_base` lists exact base package versions (`epochnum:version-release`)
  the part was built against. The manifest for exactly the booted base decides
  which parts are merged. Until the device has it (after an image update, or
  offline), activation uses a part from a manifest kept for an earlier base
  only if the booted base meets all of its requirements, has the same OS
  release and architecture, and ships none of the part's own packages; after a
  rollback, the manifest kept for that base applies again. Each part's
  extension-release carries `ID`, `VERSION_ID` and `ARCHITECTURE` of the base,
  so systemd-sysext itself refuses a part built for another OS release.

### Prebuilt sysext images (`format: "sysext-raw"`)

Not every optional extension is assembled from upstream packages. Windows
compatibility (`windows-compat`: the FEX payload and x86 guest root on ARM,
Proton on x86, and the virtio-win media) is built by Tilo
CI as one read-only file-system image, `tilo-windows-compat.raw`
(`windows-compat-sysext` in `os/Containerfile`, `os/dev/build-windows-compat-sysext.sh`),
and is **not part of the OS image**. It overlays exactly the `/usr` paths the
compatibility service and the Windows VM already name, so nothing that reads
them changes. The catalogue entry (`sysext.d/windows-compat.json`) hosts it on
`code.tilo.so` only and carries `size.download_bytes` / `size.installed_bytes`,
which the desktop must show before the person opts in
(`os_actions::windows_compat::SizeDisclosure`; display only, the manifest's
pinned sizes are what is enforced).

A `sysext-raw` part is exactly one artifact (up to 6 GiB) pinned by URL, length
and SHA-256 in a manifest signed by the same extension-manifest key as every
other manifest. `tools/extensions/sysext_image.py manifest` writes it from the
descriptor the build printed; `tools/ci/publish/extension-manifests.sh` pins
it for each promoted image and `publish.sh` signs and publishes it unchanged.
The image and its descriptor come from t's `os-windows-compat-<arch>` checks
(the `windows-compat` image of `os/image/layers.toml`), which
`publish-windows-compat-<arch>` uploads beside main's dev images
(`tools/ci/publish/windows-compat-sysext.sh`): the image under its SHA-256, the
descriptor under the commit of the dev image that installs it. An extension
that does not resolve for an image (its upstream repository out of step with
the base) keeps its last published manifest and fails the publishing check
after the others are out, rather than holding them back. On the device
the helper verifies the signature, downloads and hashes the file, and activation
(every boot, offline) re-hashes it and links it into `/var/lib/extensions` as
`<part>.raw` (copying when `/var/lib/extensions` and the state directory are
different mounts). The hash proves who built the image, not that it is safe to
merge: for a directory both have, the overlay shows the image's owner, mode and
SELinux label in place of `/usr`'s, and an image whose `usr` is owned by a build
user or unlabelled (the kernel reports `unlabeled_t`) keeps every login out and
stops the next boot in `systemd-tmpfiles-setup`. So before linking it,
activation mounts the image read-only in a private mount namespace and refuses
it unless every entry is owned by root, writable by its owner alone, without
set-id bits and labelled (on a system with SELinux), and every directory the
base has keeps the base's type, mode and label (`crates/os/extension-helper/src/image.rs`).
The build makes every entry root's, labels each from the base's file contexts
and refuses an image breaking the same rules (`os/dev/sysext-image.py`).
systemd-sysext still refuses it on another OS release or architecture through
the image's own `extension-release`. Remove deletes the image and what was kept about it;
capsules and VM disks are untouched.

An extension that breaks the start anyway is turned off by the next one: an
activation that turns an extension on or changes it marks it on trial
(`/var/lib/tilo/extensions/<id>/trial`); `tilo-extension-trial.service` starts
before systemd-sysext merges anything and moves the mark to `booting`, and
`tilo-extension-booted.service` clears it once the start reaches the graphical
target. A start that finds the mark still at `booting` takes the extension's
parts out of the search path, removes its downloads and reports it failed
("Turned off: this computer did not finish starting with it").

`tilo-extension-quarantine.service` comes at the same point in the start, before
anything merges, and reads every prebuilt image the search path holds: one that
would change `/usr` is taken out the same way. A machine that merged a payload
an earlier version accepted — one built without the labels `image.rs` now
requires — therefore still finishes starting with a version that refuses it.

The default path works without it. The compatibility planner refuses a launch
with `WindowsSupportNotInstalled`, which tells the person to turn on
Windows apps in Settings (the action behind it is
`systemctl start tilo-extension@install:windows-compat.service`, which the
existing polkit rule allows an administrator), and `tilo-windows-provision`
explains the missing media and names that action.

### Device state

| Path | What |
| --- | --- |
| `/var/lib/tilo/extensions/<id>.json` | Status, world-readable, replaced atomically |
| `/var/lib/tilo/extensions/<id>/enabled` | The owner's opt-in |
| `/var/lib/tilo/extensions/<id>/accepted.json` | Highest accepted revision per base |
| `/var/lib/tilo/extensions/<id>/bases/<base>/manifest.json{,.sig}` | The signed manifests of the last three bases (rollback) |
| `/var/lib/tilo/extensions/<id>/objects/<sha256>` | Verified artifacts those manifests pin |
| `/var/cache/tilo-extension/<id>/partial/<sha256>` | Downloads in progress, resumed by byte offset |
| `/var/lib/extensions/<part>` | The parts as last rebuilt by activation |
| `/etc/tilo/extensions/opt-in/<id>` | The installer's handoff of an opt-in, adopted once |

Status JSON: `schema`, `id`, `state` (`not-installed`, `waiting-for-network`,
`installing`, `installed`, `removing`, `failed`), `desired`, `progress`
(`{"step", "steps", "label"}` while installing), `parts` (part name to
`enabled`, `waiting`, `unsupported` or `off`), `message`, `last_error`,
`revision`, `base`, `packages` (part name to package list), `generation`
(increases after every merge or unmerge) and `updated`.

Units: `tilo-extension@<verb>:<id>.service` (polkit lets a local, active
administrator start only `install`, `remove` and `refresh` instances; it
downloads into the state above and then starts the activation),
`tilo-extension-activate.service` (every boot on which an extension is on or
still has parts to unmerge, offline, before the greeter, and after every
change; it has no mount namespace of its own, so the merge is the host's),
`tilo-extension-quarantine.service` (before systemd-sysext, on every boot where
the search path holds something, to take out a prebuilt image that would change
`/usr`), `tilo-extension-refresh.timer` (after boot, daily, and
on every update check), and NetworkManager's `90-tilo-extension` (an opt-in
made offline installs once the device is online).

## Qualify a signed candidate before publication

A signed CI artifact can be tested without updating any client's feed. Resolve
`media-codecs` inside one reviewed immutable native image, inspect every package,
URL, upstream signature, license and base constraint, then compute:

```sh
python3 tools/extensions/resolve.py content-sha256 media-codecs.json
```

Run `tools/ci/publish/extension-manifests.sh resolve` and then `publish` on main with
that exact digest-qualified image, the reviewed hash and publishing turned off (the
script's header names the variables that take them).

It re-resolves using the same production recipe and rejects any material
change before signing; with publishing turned off,
`tools/ci/publish/extension-manifests.sh` signs without publishing
(`publish.sh --sign-only`). Only
`created` and `revision` timestamps are excluded from this hash; the image,
RPM base, complete artifact metadata, URLs, hashes, licenses and requirements
are included. One explicit image and one native job are required.

The existing extension-manifest KMS role signs through temporary OIDC/STS
credentials. The same image trust key verifies the resulting detached
signature. No trust key, persistent grant, RPM payload, package-registry upload,
latest-feed update or client activation is created. The signed manifest and
signature are retained as outputs of that CI run. Download the pair with
`t outputs publish-extension-manifests-aarch64 --run RUN_ID --to candidate`
(use `x86_64` for an Intel or AMD image). Look under
`target/extension-results/<arch>/` for `media-codecs.json` and
`media-codecs.json.sig`. A normal publication exports only the checksums of
the resolved inputs.

Run the playback check with the exact pair. It downloads packages from
their publishers into a disposable container in a native test VM. Use only
the signed public manifest and its detached signature as inputs. They
appear in the run log.

```sh
arch=aarch64
file=candidate/target/extension-results/$arch/media-codecs.json
t test "codec-playback-$arch" \
  --input "manifest_gzip_base64=$(gzip -nc "$file" | base64 | tr -d '\n')" \
  --input "signature=$(cat "$file.sig")"
```

The check verifies the manifest before pulling the pinned OS image. In that
image, the test supplies the pair at the catalogue URL to the current
extension helper. The helper checks the signature with the image's trust
key, matches the RPM base and fetches the packages. The check merges the
extension, plays a synthetic H.264 clip, exercises an encrypted AirPlay
session over loopback and checks removal. The VM discards the packages.
After publication, download the public pair and repeat with those files
and `--input source=feed`. This invokes the image's own installer against
the public feed and checks the installed bytes against the supplied pair.

This covers software playback. Qualify hardware decoding on the device
itself and check activation across a reboot before a device release.

Later promotion is a separate explicit run of the same immutable image
and the same reviewed hash with publishing turned on (the default), so
re-resolution or copy drift fails rather than silently publishing an untested
package set. Revision and
creation time may advance; archive the exact signed bytes used by each test.
The publisher rechecks the copied manifest immediately before signing. Any
latest-feed publication can affect existing opted-in devices on the matching
architecture and RPM base, including other channels sharing that base.
