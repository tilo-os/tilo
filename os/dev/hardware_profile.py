"""Validated, declarative hardware definitions shared by image and UKI builders."""

import hashlib
import json
from pathlib import Path
import re
import stat
import struct
import sys
import tomllib


PROFILES_DIR = Path(__file__).resolve().parents[1] / "hardware/profiles"
DEFINITION_PATH = Path("usr/lib/tilo/hardware-profile-definition.json")
ARCH_CONFIG = {"x86_64": "CONFIG_X86_64=y", "aarch64": "CONFIG_ARM64=y"}
FIELDS = {"schema_version", "id", "architecture", "devicetree", "firmware"}
FIELDS_V2 = FIELDS | {"system_firmware"}
OPTIONAL_V2 = {"boot_modules", "always_on", "kernel_args", "wifi_wake_on_wlan", "internal_keyboards", "firmware_exclude", "crash_record",
               "dmi", "hardening_defaults", "arm64_page_size_kib"}
# A board whose firmware describes its devices (ACPI, as every x86-64 handheld
# does) has no device tree for a model-bound quirk to match on. `dmi` names the
# DMI system identity instead, so such a quirk stays confined to that model.
DMI_FIELDS = {"sys_vendor", "product_name"}
# Fedora firmware RPMs a board layer may remove (`firmware_exclude`), each with
# the /usr/lib/firmware subtrees it owns. Closed on purpose: a board can only
# drop vendor firmware known to be separable, and never one whose subtree its
# own `system_firmware` or `firmware` names. Generic images exclude nothing.
FIRMWARE_PACKAGE_TREES = {
    "nvidia-gpu-firmware": ("nvidia",),
    "amd-gpu-firmware": ("amdgpu", "radeon"),
    "intel-gpu-firmware": ("i915", "xe"),
    "intel-audio-firmware": ("intel/avs", "intel/sof", "intel/sof-ipc4", "intel/sof-tplg"),
    "intel-npu-firmware": ("intel/vpu",),
    "amd-ucode-firmware": ("amd-ucode",),
    "mt7xxx-firmware": ("mediatek",),
    "brcmfmac-firmware": ("brcm", "cypress"),
    "nxpwireless-firmware": ("nxp",),
    "tiwilink-firmware": ("ti-connectivity",),
}
INTERNAL_KEYBOARD_FIELDS = {"name", "bus", "vendor", "product", "devicetree_compatible"}
# The kernel keeps its record of a panic in memory the firmware does not clear
# on reset. Which memory that is depends on how the board is described:
#   ramoops       a reserved-memory region the board's device tree declares;
#   efi-variable  firmware variables, which wear and are the last resort;
#   block         a reserved region on a block device (pstore/blk);
#   none          this board has no such memory and leaves no record.
# Every definition must say which, so a board that leaves no record is a
# written-down decision rather than an omission.
CRASH_BACKENDS = ("ramoops", "efi-variable", "block", "none")
# Watchdogs a board's kernel can feed from userspace. `hardware` is a watchdog
# built into the board's SoC, which needs no separate module; `module` is a
# driver the board installs, and `none` is a board that has no watchdog at all.
CRASH_WATCHDOGS = ("hardware", "module", "none")
# Lockup detectors a board's kernel can panic from. `buddy` is ARM64's
# detector, which needs no NMI; `nmi` is the perf detector x86 uses; `none`
# reports a stuck CPU in the log without stopping the machine.
CRASH_LOCKUP = ("buddy", "nmi", "none")
CRASH_FIELDS = {"storage", "watchdog", "lockup"}
# A watchdog kernel argument that makes the watchdog reset a machine nobody
# feeds, and a lockup detector that panics. Both name the machine stopping as
# the thing that leaves the record; a board may only claim what its arguments
# set.
CRASH_WATCHDOG_ARGS = (
    "systemd.watchdog_sec=",
    "sbsa_gwdt.action=1",
    "nowayout=1",
)
# The argument that makes a stuck CPU panic rather than only log, per detector.
CRASH_LOCKUP_ARGS = {
    "buddy": ("nmi_watchdog=panic", "nmi_watchdog=1", "softlockup_panic=1", "hardlockup_panic=1"),
    "nmi": ("nmi_watchdog=panic", "softlockup_panic=1", "hardlockup_panic=1"),
    "none": (),
}
# Every argument any detector panics from, so a board that declares its stuck
# CPU only logs is refused when its own command line makes one panic.
CRASH_PANIC_ARGS = frozenset(arg for detector in CRASH_LOCKUP_ARGS.values() for arg in detector)
# The view actions `tilo harden` offers as `--accept` values, and the hardening
# each one relaxes. A board may default an action on when a hardware fact makes
# the feature unusable there (a handset's built-in camera and speakers need their
# kernel options built in), and that is checked here rather than by each release
# step trusting the board.
HARDENING_ACTIONS = {
    "camera": frozenset({"CONFIG_MEDIA_SUPPORT"}),
    "microphone": frozenset({"CONFIG_SND", "CONFIG_MEDIA_SUPPORT"}),
}
PROFILE_PATH = Path("usr/lib/tilo/hardware-profile.json")
PROFILE_FIELDS = {"schema_version", "id", "architecture", "devicetree", "devicetree_sha256", "target_update_ref"}
DEFAULT_TARGET_IMGREF = "registry.tilo.so/tilo/tilo:latest"


def validate_target_imgref(value, *, root=None):
    """Production by default; development requires immutable image evidence."""
    if root is not None:
        bound = development_origin(root)
        if bound is not None:
            if value != bound:
                raise ValueError("update origin differs from immutable development origin")
            return value
        if isinstance(value, str) and re.fullmatch(
            r"registry\.tilo\.so/tilo/tilo-vm(?::[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}|@sha256:[0-9a-f]{64})", value
        ):
            # A dev image admits the dev channel signed with the development
            # key (os/scripts/finalize-dev-image.py); opt-in signed boards
            # tighten that scope to the existing OS key; older dev images
            # admitted it unsigned.
            # Both the immutable dev build and the repository's actual
            # policy must agree; a live medium or environment variable alone
            # cannot enable this origin for a production target.
            build = trusted_path(root, Path("usr/lib/tilo/image-build"), regular=True)
            policy = trusted_path(root, Path("etc/containers/policy.json"), regular=True)
            if build.stat().st_size > 16 or build.read_bytes() != b"dev\n":
                raise ValueError("tilo-vm update origin requires the immutable dev build")
            role = trusted_path(root, Path("usr/lib/tilo/image-role"), regular=True)
            server = role.stat().st_size <= 16 and role.read_bytes() == b"server\n"
            if policy.stat().st_size > 65536:
                raise ValueError("development container policy is too large")
            admission = json.loads(policy.read_bytes()).get("transports", {}).get("docker", {}).get(
                "registry.tilo.so/tilo/tilo-vm")
            def signed(key):
                return [{"type": "sigstoreSigned", "keyPath": "/" + key,
                         "signedIdentity": {"type": "matchRepository"}}]
            keys = ("usr/share/tilo/cosign-dev.pub", "usr/share/tilo/cosign.pub")
            if not server and admission == [{"type": "insecureAcceptAnything"}]:
                return value
            for key in keys:
                if admission == signed(key):
                    trusted_path(root, Path(key), regular=True)
                    return value
            raise ValueError("tilo-vm update origin requires its development repository policy")
    # Board images can carry private firmware and follow the forge's private
    # repository; every other image follows the public one. Both require
    # the release signature.
    if not isinstance(value, str) or not re.fullmatch(
        r"(?:registry\.tilo\.so|code\.tilo\.so)/tilo/tilo(?:-host)?(?::[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}|@sha256:[0-9a-f]{64})", value
    ):
        raise ValueError("TILO_TARGET_IMGREF must explicitly name a valid tag or sha256 digest in a signature-required Tilo repository (registry.tilo.so/tilo/tilo, or code.tilo.so/tilo/tilo for board images)")
    return value


DEVELOPMENT_PATH = Path("usr/share/tilo/development-trust")
DEVELOPMENT_ORIGIN = DEVELOPMENT_PATH / "origin.json"


def development_target(value, architecture=None):
    """One explicitly selected development repository, never production."""
    match = re.fullmatch(r"([a-z0-9](?:[a-z0-9.-]*[a-z0-9])?)(?::([0-9]{1,5}))?/(tilo-development/os|tilo/tilo-development)(:[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}|@sha256:[0-9a-f]{64})", value or "")
    if not match:
        raise ValueError("development origin must name an approved development repository with an explicit tag or digest")
    host, port, path, selector = match.groups()
    if architecture is not None and architecture not in ARCH_CONFIG:
        raise ValueError("unsupported development image architecture")
    retained = host == "registry.tilo.so" and port is None and path == "tilo/tilo-development"
    if (host in ("registry.tilo.so", "code.tilo.so") or path == "tilo/tilo-development") and not retained:
        raise ValueError("retained development repository must use its exact HTTPS registry identity")
    if host == "localhost" or ".." in host or any(not part or part.startswith('-') or part.endswith('-') for part in host.split('.')):
        raise ValueError("development registry host is invalid or a production alias")
    if retained and selector.startswith(':'):
        tag_architecture = re.fullmatch(r"(?:[A-Za-z0-9_][A-Za-z0-9_.-]*-)?(x86_64|aarch64)", selector[1:])
        if tag_architecture is None or (architecture is not None and tag_architecture[1] != architecture):
            raise ValueError("retained development update tag must identify the matching native architecture")
    if port and (not 1 <= int(port) <= 65535 or str(int(port)) != port):
        raise ValueError("development registry port must be canonical and valid")
    registry = host + (":" + port if port else "")
    return {"target_update_ref": value, "repository": registry + "/" + path,
            "registry": registry, "tls_required": host != "127.0.0.1"}


def development_policy(repository):
    return {"default": [{"type": "reject"}], "transports": {"docker": {repository: [
        {"type": "sigstoreSigned", "keyPath": "/usr/share/tilo/cosign.pub",
         "signedIdentity": {"type": "matchRepository"}}]}}}


def development_origin(root):
    directory = root / DEVELOPMENT_PATH
    if not directory.exists() and not directory.is_symlink():
        return None
    def read(relative):
        path = trusted_path(root, relative, regular=True)
        if path.stat().st_size > 65536:
            raise ValueError("development origin input is too large")
        return path.read_bytes()
    document = json.loads(read(DEVELOPMENT_ORIGIN))
    if set(document) != {"schema", "purpose", "target_update_ref", "manifest_sha256"} or type(document['schema']) is not int or document['schema'] != 1 or document['purpose'] != 'tilo-development':
        raise ValueError("invalid immutable development origin metadata")
    selected = development_target(document['target_update_ref'])
    manifest_bytes = read(DEVELOPMENT_PATH / 'manifest.json')
    if hashlib.sha256(manifest_bytes).hexdigest() != document['manifest_sha256']:
        raise ValueError("development origin public manifest binding differs")
    provenance = json.loads(read(DEVELOPMENT_PATH / 'provenance.json'))
    if provenance.get('purpose') != 'tilo-development' or provenance.get('manifest_sha256') != document['manifest_sha256']:
        raise ValueError('development origin provenance differs')
    manifest = json.loads(manifest_bytes)
    if set(manifest) != {'schema', 'purpose', 'sha256'} or manifest['schema'] != 1 or manifest['purpose'] != 'tilo-development':
        raise ValueError("invalid development public manifest")
    names = {'cosign.pub', 'tpm2-pcr-signing.public.pem', 'efi-signing.crt', 'registry-owner.pub'}
    if set(manifest['sha256']) != names:
        raise ValueError("development public identities are incomplete")
    for name in names:
        if hashlib.sha256(read(DEVELOPMENT_PATH / name)).hexdigest() != manifest['sha256'][name]:
            raise ValueError("development public identity differs from manifest")
    for name in ('cosign.pub', 'tpm2-pcr-signing.public.pem'):
        if read(Path('usr/share/tilo') / name) != read(DEVELOPMENT_PATH / name):
            raise ValueError("installed development key differs from bound public identity")
    owner = read(DEVELOPMENT_PATH / 'registry-owner.pub').strip()
    installed_owner = read(Path('usr/share/tilo/trust/tilo-main-registry-owner.pub')).strip()
    if (not re.fullmatch(rb'[0-9a-f]{64}', owner) or owner == b'0' * 64
            or installed_owner != owner):
        raise ValueError("installed development registry owner differs from bound public identity")
    if json.loads(read(Path('etc/containers/policy.json'))) != development_policy(selected['repository']):
        raise ValueError("development update policy must require the bound signature identity and reject other origins")
    attachments = ('docker:\n  "' + selected['repository'] + '":\n    use-sigstore-attachments: true\n').encode()
    transport = ('[[registry]]\nlocation = "' + selected['registry'] + '"\ninsecure = ' + str(not selected['tls_required']).lower() + '\n').encode()
    if read(Path('etc/containers/registries.d/tilo-development.yaml')) != attachments or read(Path('etc/containers/registries.conf.d/99-tilo-development.conf')) != transport:
        raise ValueError("development registry transport or signature attachment configuration differs")
    return document['target_update_ref']


def trusted_path(root, relative, *, regular):
    """Reject writable, non-root-owned or redirected immutable image inputs."""
    current = root
    for index, part in enumerate(("", *relative.parts)):
        if part:
            current = current / part
        info = current.lstat()
        if stat.S_ISLNK(info.st_mode):
            raise ValueError(f"hardware profile input contains a symlink: {current}")
        if info.st_uid != 0 or info.st_mode & 0o022:
            raise ValueError(f"hardware profile input must be root-owned and not group/world writable: {current}")
        if regular and index == len(relative.parts):
            if not stat.S_ISREG(info.st_mode):
                raise ValueError(f"hardware profile input is not a regular file: {current}")
        elif not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"hardware profile input is not a directory: {current}")
    return current


# tilo-board-successor reads the installed profile, the installer resolves its
# update origin and its development target UKI its pinned DTB with a compiled
# copy of read_profile, development_origin, validate_target_imgref,
# trusted_path, install_update_origin and resolve_profile
# (crates/os/board-successor/src/profile.rs). Change what they accept in
# both places; crates/os/board-successor/tests/profile.rs pins the copy.
def read_profile(root):
    candidate = root / PROFILE_PATH
    if not candidate.exists() and not candidate.is_symlink():
        definition = root / DEFINITION_PATH
        if definition.exists() or definition.is_symlink():
            raise ValueError("hardware definition has no generated hardware profile")
        return None
    profile = trusted_path(root, PROFILE_PATH, regular=True)
    if profile.stat().st_size > 16384:
        raise ValueError("hardware profile is too large")
    data = json.loads(profile.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or set(data) != PROFILE_FIELDS:
        raise ValueError("hardware profile has missing or unknown fields")
    if type(data["schema_version"]) is not int or data["schema_version"] != 1:
        raise ValueError("unsupported hardware profile schema")
    definition = read_definition(trusted_path(root, DEFINITION_PATH, regular=True))
    if data["id"] != definition["id"]:
        raise ValueError("hardware profile id does not match its image-owned definition")
    if data["architecture"] != definition["architecture"]:
        raise ValueError("hardware profile requires a matching native image architecture")
    validate_target_imgref(data["target_update_ref"], root=root)
    if development_origin(root) is not None:
        development_target(data["target_update_ref"], data["architecture"])
    return data


def install_update_origin(root, override=""):
    bound_development = development_origin(root)
    data = read_profile(root)
    if data is None:
        return validate_target_imgref(override or bound_development or DEFAULT_TARGET_IMGREF, root=root)
    bound = data["target_update_ref"]
    if override and override != bound:
        raise ValueError("TILO_TARGET_IMGREF conflicts with the image-owned hardware profile update reference")
    return bound


def profile_id(value):
    if not isinstance(value, str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", value):
        raise ValueError("invalid hardware profile id")
    return value


def relative_path(value):
    if not isinstance(value, str) or not value or any(
        part in ("", ".", "..") or not re.fullmatch(r"[A-Za-z0-9_.+,-]+", part)
        for part in value.split("/")
    ):
        raise ValueError("hardware definition path must be a safe relative path")
    return Path(value)


def validate_definition(data):
    if not isinstance(data, dict):
        raise ValueError("hardware definition has missing or unknown fields")
    schema = data.get("schema_version")
    if schema == 1:
        expected_fields, optional_fields = FIELDS, set()
    elif schema == 2:
        expected_fields, optional_fields = FIELDS_V2, OPTIONAL_V2
    else:
        expected_fields, optional_fields = None, set()
    if expected_fields is None or set(data) - (expected_fields | optional_fields) or expected_fields - set(data):
        if type(schema) is not int or schema not in (1, 2):
            raise ValueError("unsupported hardware definition schema")
        raise ValueError("hardware definition has missing or unknown fields")
    if type(schema) is not int:
        raise ValueError("unsupported hardware definition schema")
    profile_id(data["id"])
    if data["id"] == "generic":
        raise ValueError("generic is reserved for the standard firmware boot path")
    if not isinstance(data["architecture"], str) or data["architecture"] not in ARCH_CONFIG:
        raise ValueError("unsupported hardware definition architecture")
    if "arm64_page_size_kib" in data:
        size = data["arm64_page_size_kib"]
        if data["architecture"] != "aarch64" or type(size) is not int or size not in (4, 16, 64):
            raise ValueError("ARM64 page size requires an aarch64 board and 4, 16 or 64 KiB")
    if data["devicetree"] is not None:
        dtb = relative_path(data["devicetree"])
        if data["architecture"] != "aarch64" or dtb.suffix != ".dtb":
            raise ValueError("device-tree profiles require an aarch64 DTB")
    firmware = data["firmware"]
    if not isinstance(firmware, dict) or len(firmware) > 256:
        raise ValueError("hardware definition firmware must be a bounded file mapping")
    destinations = set()
    for source, destination in firmware.items():
        if len(relative_path(source).parts) != 1:
            raise ValueError("hardware firmware source must be a basename")
        relative_path(destination)
        if any(destination == other or destination.startswith(other + "/") or other.startswith(destination + "/")
               for other in destinations):
            raise ValueError("hardware firmware destinations must be unique and must not overlap")
        destinations.add(destination)
    system_firmware = data.get("system_firmware", [])
    if not isinstance(system_firmware, list) or len(system_firmware) > 256:
        raise ValueError("hardware definition system firmware must be a bounded path list")
    system_paths = set()
    for path in system_firmware:
        relative_path(path)
        if any(path == other or path.startswith(other + "/") or other.startswith(path + "/")
               for other in system_paths):
            raise ValueError("hardware definition system firmware paths must be unique and must not overlap")
        if any(path == destination or path.startswith(destination + "/") or destination.startswith(path + "/")
               for destination in destinations):
            raise ValueError("system firmware must not overlap local firmware destinations")
        system_paths.add(path)
    excluded = data.get("firmware_exclude", [])
    if not isinstance(excluded, list) or len(excluded) > len(FIRMWARE_PACKAGE_TREES):
        raise ValueError("hardware definition firmware_exclude must be a bounded package list")
    if len(set(map(str, excluded))) != len(excluded):
        raise ValueError("hardware definition firmware_exclude packages must be unique")
    needed = [*system_paths, *destinations]
    for package in excluded:
        if not isinstance(package, str) or package not in FIRMWARE_PACKAGE_TREES:
            raise ValueError("hardware definition firmware_exclude names a package that may not be removed")
        for tree in FIRMWARE_PACKAGE_TREES[package]:
            if any(path == tree or path.startswith(tree + "/") or tree.startswith(path + "/") for path in needed):
                raise ValueError(f"firmware_exclude {package} would remove firmware the definition names")
    boot_modules = data.get("boot_modules", [])
    if not isinstance(boot_modules, list) or len(boot_modules) > 64:
        raise ValueError("hardware definition boot modules must be a bounded name list")
    seen_modules = set()
    for name in boot_modules:
        if not isinstance(name, str) or not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", name):
            raise ValueError("hardware definition boot module name is invalid")
        if name in seen_modules:
            raise ValueError("hardware definition boot module names must be unique")
        seen_modules.add(name)
    if type(data.get("always_on", False)) is not bool:
        raise ValueError("hardware definition always_on must be a boolean")
    if "wifi_wake_on_wlan" in data:
        # This is a reviewed hardware safety policy, not a generic wake editor.
        if (type(data["wifi_wake_on_wlan"]) is not int or data["wifi_wake_on_wlan"] != 0
                or data["id"] != "lenovo-83ed" or data["architecture"] != "aarch64"
                or data["devicetree"] != "qcom/x1e80100-lenovo-yoga-slim7x.dtb"):
            raise ValueError("Wi-Fi wake policy requires the Lenovo 83ED definition and disabled WoWLAN")
    validate_dmi(data)
    validate_internal_keyboards(data)
    # Every board declares where its record of a crash goes, so a board that
    # keeps none is a written-down decision rather than an omission.
    validate_crash_report(data, schema)
    validate_hardening_defaults(data)
    kernel_args = data.get("kernel_args", [])
    if not isinstance(kernel_args, list) or len(kernel_args) > 16:
        raise ValueError("hardware definition kernel arguments must be a bounded list")
    for argument in kernel_args:
        # One unquoted token each: the argument is sealed into the UKI command
        # line verbatim, so whitespace or quotes would split or merge arguments.
        # A value may carry a further `=`, as the kernel's own sub-option
        # syntax does ("video=<connector>:<option>=<value>").
        if not isinstance(argument, str) or not re.fullmatch(r"[A-Za-z0-9_.-]{1,64}(?:=[A-Za-z0-9_.,:/-]{1,128})*", argument):
            raise ValueError("hardware definition kernel argument is invalid")
    if len(set(kernel_args)) != len(kernel_args):
        raise ValueError("hardware definition kernel arguments must be unique")
    return data


def validate_hardening_defaults(data):
    """The hardening actions a board accepts by default, and why it may.

    A board whose kernel carries no camera or audio support cannot offer them
    at all, so the hardening that removes those interfaces is meaningless there
    and the board says so once, in the definition the image is built from,
    instead of every release step carrying a list of board names. The driver is
    named as well as the action: relaxing hardening without the feature behind
    it would be a hole opened for nothing.
    """
    actions = data.get("hardening_defaults", [])
    if not isinstance(actions, list) or len(actions) > len(HARDENING_ACTIONS):
        raise ValueError("hardware definition hardening defaults must be a bounded action list")
    seen = set()
    for entry in actions:
        if not isinstance(entry, dict) or set(entry) != {"action", "driver"}:
            raise ValueError("hardware definition hardening default has missing or unknown fields")
        action, driver = entry["action"], entry["driver"]
        if not isinstance(action, str) or action not in HARDENING_ACTIONS:
            raise ValueError("hardware definition hardening default names an unsupported action")
        if not isinstance(driver, str) or not re.fullmatch(r"CONFIG_[A-Z0-9_]+", driver):
            raise ValueError("hardware definition hardening default driver must name a kernel option")
        if driver not in HARDENING_ACTIONS[action]:
            raise ValueError("hardware definition hardening default names a driver its action does not cover")
        if action in seen:
            raise ValueError("hardware definition hardening defaults must be unique")
        seen.add(action)


def validate_internal_keyboards(data):
    """Built-in keyboards libinput must be told are internal.

    libinput pairs a touchpad with a keyboard for disable-while-typing only
    when it tags that keyboard internal, which its own quirks do for PS/2
    keyboards alone. Each entry becomes one libinput quirk section, so every
    value is checked against what a quirks file can carry verbatim: no glob
    characters, no line breaks, nothing that widens the match.
    """
    keyboards = data.get("internal_keyboards", [])
    if not isinstance(keyboards, list) or len(keyboards) > 8:
        raise ValueError("hardware definition internal keyboards must be a bounded list")
    if keyboards and data["devicetree"] is None and "dmi" not in data:
        # Something has to confine the quirk to this board: the device tree's
        # compatible, or the DMI identity of a firmware-described board.
        raise ValueError("hardware definition internal keyboards require a device-tree or DMI board")
    seen = set()
    for keyboard in keyboards:
        if not isinstance(keyboard, dict) or set(keyboard) != INTERNAL_KEYBOARD_FIELDS:
            raise ValueError("hardware definition internal keyboard has missing or unknown fields")
        if not all(isinstance(value, str) for value in keyboard.values() if value is not None):
            raise ValueError("hardware definition internal keyboard fields must be strings")
        if keyboard["bus"] not in ("i2c", "spi"):
            # USB and Bluetooth keyboards are external to libinput, PS/2
            # ones already internal: only these two buses need the quirk.
            raise ValueError("hardware definition internal keyboard bus must be i2c or spi")
        if not all(re.fullmatch(r"[0-9A-F]{4}", keyboard[field]) for field in ("vendor", "product")):
            raise ValueError("hardware definition internal keyboard ids must be four uppercase hex digits")
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 :._()-]{0,79}", keyboard["name"]):
            raise ValueError("hardware definition internal keyboard name is invalid")
        # A device-tree board confines the quirk by its compatible; a
        # firmware-described one has no compatible and is confined by the
        # definition's DMI identity instead. Requiring exactly the one that
        # matches the board keeps a quirk from naming an identity that cannot
        # both apply and be true of the machine it runs on.
        compatible = keyboard["devicetree_compatible"]
        if data["devicetree"] is None:
            if compatible is not None:
                raise ValueError("hardware definition internal keyboard on a DMI board has no device-tree compatible")
        elif not isinstance(compatible, str) or not re.fullmatch(
                r"[a-z0-9][a-z0-9._-]*,[a-z0-9][a-z0-9._-]*", compatible):
            raise ValueError("hardware definition internal keyboard device-tree compatible is invalid")
        identity = (keyboard["bus"], keyboard["vendor"], keyboard["product"])
        if identity in seen:
            raise ValueError("hardware definition internal keyboards must be unique")
        seen.add(identity)


def validate_dmi(data):
    """The DMI system identity a firmware-described board matches on.

    `sys_vendor` and `product_name` are what `/sys/class/dmi/id` holds for a
    machine. A libinput quirk matches them through `MatchDMIModalias=dmi:`
    plus the kernel's `dmi:<sys_vendor>:<product_name>:` modalias prefix, so a
    colon, which is what separates those fields there, cannot appear in
    either value.
    """
    if "dmi" not in data:
        return
    dmi = data["dmi"]
    if not isinstance(dmi, dict) or set(dmi) != DMI_FIELDS:
        raise ValueError("hardware definition DMI has missing or unknown fields")
    for field in sorted(DMI_FIELDS):
        if not isinstance(dmi[field], str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 ._()-]{0,63}", dmi[field]):
            raise ValueError(f"hardware definition DMI {field} is invalid")
    if data["devicetree"] is not None:
        # A device tree already names the model, and two identities could
        # disagree about which board an image was built for.
        raise ValueError("hardware definition DMI requires a firmware-described board")


def validate_crash_report(data, schema):
    """The board's record of a crash, what resets it and what panics first.

    An image must be able to say, for every board it ships, where the kernel's
    record of a panic goes and what resets a machine that stops responding.
    All three are declared here rather than discovered at boot, because a
    board that leaves nothing behind after a hang says nothing about it.

    The declaration is held to the board's kernel arguments: a board may name
    a watchdog or a lockup detector only when its own command line sets it.
    A board that cannot reset itself, and a board whose stuck CPU only logs,
    say so - but the arguments that would record the hang have to agree.
    """
    record = data.get("crash_record")
    message = "hardware definition crash record must name a storage backend, a watchdog and a lockup detector"
    if schema == 1:
        # Schema 1 predates the record and is still accepted as-is; a board
        # that moves to schema 2 states it.
        return
    if not isinstance(record, dict) or len(record) > 16:
        raise ValueError(message)
    if set(record) - CRASH_FIELDS:
        raise ValueError("hardware definition crash record has missing or unknown fields")
    if not CRASH_FIELDS <= set(record):
        raise ValueError(message)
    if record["storage"] not in CRASH_BACKENDS:
        raise ValueError("hardware definition crash record storage must name a supported backend")
    if record["watchdog"] not in CRASH_WATCHDOGS:
        raise ValueError("hardware definition crash record watchdog must name a supported watchdog")
    if record["lockup"] not in CRASH_LOCKUP:
        raise ValueError("hardware definition crash record lockup must name a supported detector")
    # ramoops and pstore/blk are memory the board's own device tree reserves;
    # a board described by firmware has neither.
    if data["devicetree"] is None and record["storage"] in ("ramoops", "block"):
        raise ValueError("hardware definition crash record storage requires a device-tree board")
    validate_crash_kernel_args(data, record)
    if record["watchdog"] == "module" and not any(
            isinstance(name, str) and name.endswith("_wdt") for name in data.get("boot_modules", [])):
        # The watchdog driver has to reach the initramfs to be fed from boot.
        raise ValueError("hardware definition crash record watchdog module must be a boot module")


def validate_crash_kernel_args(data, record):
    """The board's kernel arguments must record the hang it declares."""
    args = data.get("kernel_args", [])
    if not isinstance(args, list):
        return
    if record["watchdog"] == "none":
        for arg in args:
            if isinstance(arg, str) and arg.startswith(CRASH_WATCHDOG_ARGS):
                raise ValueError("hardware definition crash record watchdog must name the watchdog its arguments feed")
    elif not any(isinstance(arg, str) and arg.startswith(CRASH_WATCHDOG_ARGS) for arg in args):
        raise ValueError("hardware definition crash record watchdog requires a kernel argument that feeds it")
    # A board whose detector only reports must not panic from a stuck CPU.
    panic_args = CRASH_LOCKUP_ARGS[record["lockup"]] if record["lockup"] != "none" else CRASH_PANIC_ARGS
    set_args = [arg for arg in args if isinstance(arg, str) and arg in panic_args]
    if record["lockup"] == "none" and set_args:
        raise ValueError("hardware definition crash record lockup must name the detector its arguments panic from")
    if record["lockup"] != "none" and not set_args:
        raise ValueError("hardware definition crash record lockup requires a kernel argument that panics")


def read_definition(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 65536:
        raise ValueError("hardware definition must be a regular bounded file")
    return validate_definition(json.loads(path.read_text(encoding="utf-8")))


# These models share the J274 external USB boot requirements. The kernel
# acceptance run checks the model and SoC against each packaged reference
# tree. The bootloader supplies the actual tree with per-machine properties.
APPLE_USB_MODELS = {
    "t8103": ("j274", "j293", "j313", "j456", "j457"),
    "t6000": ("j314s", "j316s"),
    "t6001": ("j314c", "j316c", "j375c"),
    "t6002": ("j375d",),
    "t8112": ("j413", "j415", "j473", "j493"),
    "t6020": ("j414s", "j416s", "j474s"),
    "t6021": ("j414c", "j416c", "j475c"),
    "t6022": ("j180d", "j475d"),
    "t6030": ("j514s", "j516s"),
    "t6031": ("j514c", "j516c"),
    "t6032": ("j575d",),
    "t6041": ("j575c",),
    "t6034": ("j514m", "j516m"),
    "t8122": ("j433", "j434", "j504", "j613", "j615"),
    "t8132": ("j604", "j623", "j624", "j713", "j715", "j773g"),
}

APPLE_USB_SOC = {f"apple-{board}": soc for soc, boards in APPLE_USB_MODELS.items() for board in boards}


def load_definition(name, directory=PROFILES_DIR):
    profile_id(name)
    # Materialize a full definition with the requested ID before it enters
    # the image. Neither the installed profile nor its updates use aliases.
    soc = APPLE_USB_SOC.get(name)
    source = "apple-j274" if soc else name
    path = directory / f"{source}.json"
    if not path.exists():
        raise ValueError(f"unsupported hardware profile: {name}")
    if directory.is_symlink():
        raise ValueError("hardware definition directory must not be a symlink")
    definition = read_definition(path)
    if definition["id"] != source:
        raise ValueError("hardware definition id does not match its filename")
    if soc:
        if definition["devicetree"] is not None or definition.get("arm64_page_size_kib") != 16:
            raise ValueError("Apple USB boot needs a firmware device tree and a 16 KiB kernel")
        definition["id"] = name
        m3_spmi_laptop = soc in {"t6030", "t6031", "t6034"} or name in {"apple-j613", "apple-j615"}
        # Internal input has to work before mounting the root filesystem.
        # The firmware tree selects the actual devices on these MacBooks.
        if name in {"apple-j293", "apple-j313", "apple-j314s", "apple-j314c", "apple-j316s", "apple-j316c"}:
            definition["boot_modules"].extend(["spi-apple", "spi-hid-apple-of", "hid-magicmouse"])
        elif m3_spmi_laptop or name in {
            "apple-j413", "apple-j415", "apple-j493", "apple-j414s", "apple-j414c",
            "apple-j416s", "apple-j416c", "apple-j504",
            "apple-j604", "apple-j713", "apple-j715",
        }:
            definition["boot_modules"].extend(["apple-dockchannel", "apple-rtkit-helper",
                                               "dockchannel-hid", "hid-magicmouse"])
        # The boot drive needs the power controller for this particular Mac.
        if soc in {"t6032", "t6041"}:
            # Rear USB-A uses PCIe xHCI, independent of the Type-C ports.
            for module in ("tps6598x", "phy-apple-atc", "dwc3-apple", "dwc3", "xhci-plat-hcd"):
                definition["boot_modules"].remove(module)
        elif m3_spmi_laptop or soc == "t8132":
            definition["boot_modules"].remove("tps6598x")
            definition["boot_modules"].extend(["spmi-apple-controller", "sn201202x"])
        # These Macs share a kernel and the firmware supplies the tree. Seal
        # the selected profile into the UKI so an export can check it offline.
        definition.setdefault("kernel_args", []).append(f"tilo.hardware={name}")
    return definition


def check_page_size(definition, config_lines):
    size = definition.get("arm64_page_size_kib")
    if size is not None and f"CONFIG_ARM64_{size}K_PAGES=y" not in config_lines:
        raise ValueError(f"hardware profile requires a {size} KiB ARM64 kernel")


def resolve_profile(root: Path, kver: str, architecture: str) -> Path | None:
    data = read_profile(root)
    if data is None:
        return None
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]*", kver):
        raise ValueError("invalid kernel version for hardware profile")
    definition = read_definition(trusted_path(root, DEFINITION_PATH, regular=True))
    if architecture not in ARCH_CONFIG or data["architecture"] != architecture or definition["architecture"] != architecture:
        raise ValueError("hardware profile requires a matching native image architecture")
    if "arm64_page_size_kib" in definition:
        config = trusted_path(root, Path(f"usr/lib/modules/{kver}/config"), regular=True)
        check_page_size(definition, config.read_text(encoding="utf-8").splitlines())
    # The reviewed definition is copied into the sealed rootfs. It binds the
    # model to this kernel's DTB without model-specific branches in the builder.
    if definition["devicetree"] is None:
        if data["devicetree"] is not None or data["devicetree_sha256"] is not None:
            raise ValueError("firmware-provided device tree profile must not override a DTB")
        return None
    relative = Path(f"usr/lib/modules/{kver}/dtb") / definition["devicetree"]
    if data["devicetree"] != f"/{relative.as_posix()}":
        raise ValueError("hardware profile device tree does not match this kernel and model")
    digest = data["devicetree_sha256"]
    if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError("hardware profile has no valid pinned DTB SHA-256")
    dtb = trusted_path(root, relative, regular=True)
    payload = dtb.read_bytes()
    if len(payload) < 40 or struct.unpack_from(">II", payload) != (0xD00DFEED, len(payload)):
        raise ValueError("hardware profile device tree has an invalid flattened-device-tree header")
    if hashlib.sha256(payload).hexdigest() != digest:
        raise ValueError("hardware profile device tree does not match its pinned SHA-256")
    return dtb



def release_board(name):
    """Only a board with its own release build may have an update series."""
    with (PROFILES_DIR.parents[1] / "image/layers.toml").open("rb") as source:
        boards = tomllib.load(source)["release_boards"]
    for board in boards:
        if board["name"] == name:
            return board
    raise ValueError(f"{name} is not a release board")


def main():
    try:
        if len(sys.argv) == 3 and sys.argv[1] in ("--release-architecture", "--release-platform", "--release-repository"):
            board = release_board(sys.argv[2])
            if sys.argv[1] == "--release-architecture":
                print(load_definition(board["name"])["architecture"])
            elif sys.argv[1] == "--release-repository":
                name = board["name"]
                if name == "lenovo-83ed":
                    print("code.tilo.so/tilo/tilo")
                elif name in ("lenovo-21n1-lcd", "lenovo-21n1-oled", "dell-xps13-9345") and not load_definition(name)["firmware"]:
                    print("registry.tilo.so/tilo/tilo")
                else:
                    raise ValueError(f"{name} has no approved release repository")
            else:
                print(board["platform"])
            return
        if len(sys.argv) == 3 and sys.argv[1] in ("--architecture", "--devicetree"):
            print(load_definition(sys.argv[2])[sys.argv[1][2:]] or "")
            return
        if len(sys.argv) == 3 and sys.argv[1] == "--development-target":
            print(development_target(sys.argv[2])["target_update_ref"])
            return
        development_build = len(sys.argv) == 7 and sys.argv[-1] == "--development-trust"
        if development_build:
            sys.argv.pop()
        if len(sys.argv) != 6:
            raise ValueError("usage: hardware_profile.py PROFILE DEFINITIONS ARCHITECTURE FIRMWARE_ROOT TARGET_UPDATE_REF")
        name, directory, architecture, firmware_root, target_update_ref = sys.argv[1:]
        definition = load_definition(name, Path(directory))
        if architecture != definition["architecture"]:
            raise ValueError(f"{name} requires a native {definition['architecture']} builder")
        if definition["firmware"]:
            manifest = Path(firmware_root) / name / "manifest.json"
            if not manifest.is_file() or manifest.stat().st_size == 0:
                raise ValueError(f"stage the {name} firmware manifest first")
        if development_build:
            development_target(target_update_ref, architecture)
        else:
            validate_target_imgref(target_update_ref)
    except (OSError, ValueError, TypeError) as error:
        raise SystemExit(f"hardware profile rejected: {error}") from error


if __name__ == "__main__":
    main()

