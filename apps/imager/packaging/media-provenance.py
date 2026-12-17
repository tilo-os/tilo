#!/usr/bin/env python3
"""Bind final installer build provenance to a qcow2 before release packaging.

This records build provenance, not a physical boot or UKI acceptance result.
The release catalog/signatures authenticate the packaged media independently.
"""

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

REPO = Path(__file__).resolve().parents[3]
# Import this file directly. Searching os/dev for modules makes unrelated scripts
# inputs to every installer build.
spec = importlib.util.spec_from_file_location("hardware_profile", REPO / "os/dev/hardware_profile.py")
hardware = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hardware)

FIELDS = {"schema_version", "source_image_id", "architecture", "hardware_profile",
          "profile_json", "profile_sha256", "definition", "qcow2_sha256", "qcow2_size"}
CONTAINER_READ = """
import json, sys
from pathlib import Path
sys.path.insert(0, '/run/tilo-media-validation')
from hardware_profile import read_profile, read_definition, trusted_path, PROFILE_PATH, DEFINITION_PATH
profile = read_profile(Path('/'))
print(json.dumps({
    'profile_json': (Path('/') / PROFILE_PATH).read_bytes().decode('utf-8') if profile is not None else None,
    'definition': read_definition(trusted_path(Path('/'), DEFINITION_PATH, regular=True)) if profile is not None else None,
}))
"""


def digest(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError("installer qcow2 must be a nonempty regular file")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def snapshot_profile(snapshot, architecture):
    if architecture not in hardware.ARCH_CONFIG:
        raise ValueError("unsupported media architecture")
    payload = snapshot["profile_json"]
    definition = snapshot["definition"]
    if payload is None:
        if definition is not None:
            raise ValueError("hardware definition is missing its generated profile")
        return "generic", None, None
    if not isinstance(payload, str) or len(payload.encode()) > 16384:
        raise ValueError("invalid generated hardware profile payload")
    data = json.loads(payload)
    definition = hardware.validate_definition(definition)
    if not isinstance(data, dict) or set(data) != hardware.PROFILE_FIELDS:
        raise ValueError("generated hardware profile has missing or unknown fields")
    if type(data["schema_version"]) is not int or data["schema_version"] != 1:
        raise ValueError("unsupported generated hardware profile schema")
    name = hardware.profile_id(data["id"])
    if name != definition["id"] or data["architecture"] != architecture or definition["architecture"] != architecture:
        raise ValueError("generated hardware profile identity does not match the image architecture")
    if hardware.load_definition(name) != definition:
        raise ValueError("final image hardware definition differs from the reviewed packaging definition")
    origin = hardware.validate_target_imgref(data["target_update_ref"])
    return name, hashlib.sha256(payload.encode()).hexdigest(), origin


def image_metadata(image):
    inspection = subprocess.check_output(
        ["podman", "image", "inspect", image, "--format", "{{.Id}} {{.Architecture}}"], text=True
    ).strip().split()
    if len(inspection) != 2 or not re.fullmatch(r"(?:sha256:)?[0-9a-f]{64}", inspection[0]):
        raise ValueError("final installer image has no immutable OCI identity")
    native_id, architecture = inspection
    native_id = native_id.removeprefix("sha256:")
    image_id = "sha256:" + native_id
    architecture = {"arm64": "aarch64", "amd64": "x86_64"}.get(architecture, architecture)
    # Validate immutable, root-owned profile metadata inside the final image.
    # Pin the run to the inspected ID so a changing tag cannot swap its bytes.
    with tempfile.TemporaryDirectory(prefix="tilo-media-validator-") as validation_dir:
        shutil.copyfile(REPO / "os/dev/hardware_profile.py", Path(validation_dir) / "hardware_profile.py")
        snapshot = json.loads(subprocess.check_output([
            "podman", "run", "--rm", "--network=none", "--read-only", "--user=0",
            "--volume", f"{validation_dir}:/run/tilo-media-validation:ro,Z",
            "--entrypoint", "python3", native_id, "-c", CONTAINER_READ,
        ], text=True))
    name, profile_hash, _ = snapshot_profile(snapshot, architecture)
    return {
        "schema_version": 1, "source_image_id": image_id,
        "architecture": architecture, "hardware_profile": name,
        "profile_json": snapshot["profile_json"], "profile_sha256": profile_hash,
        "definition": snapshot["definition"],
    }


def create(image, qcow, expected_profile=None):
    record = image_metadata(image)
    if expected_profile is not None and record["hardware_profile"] != expected_profile:
        raise ValueError("installer hardware profile changed during disk assembly")
    record.update(qcow2_sha256=digest(qcow), qcow2_size=qcow.stat().st_size)
    sidecar = Path(str(qcow) + ".hardware.json")
    if sidecar.is_symlink():
        raise ValueError("media provenance destination must not be a symlink")
    sidecar.write_text(json.dumps(record, indent=2) + "\n")
    return sidecar


def validate(qcow, architecture, name):
    hardware.profile_id(name)
    if architecture not in hardware.ARCH_CONFIG:
        raise ValueError("unsupported media architecture")
    if name != "generic" and hardware.load_definition(name)["architecture"] != architecture:
        raise ValueError("hardware profile requires its declared media architecture")
    sidecar = Path(str(qcow) + ".hardware.json")
    if sidecar.is_symlink():
        raise ValueError("media provenance sidecar must not be a symlink")
    if not sidecar.is_file() or sidecar.stat().st_size > 131072:
        raise ValueError("media requires a bounded regular .hardware.json provenance sidecar")
    record = json.loads(sidecar.read_text())
    if not isinstance(record, dict) or set(record) != FIELDS or type(record["schema_version"]) is not int or record["schema_version"] != 1:
        raise ValueError("invalid media provenance schema")
    actual_name, profile_hash, origin = snapshot_profile(record, architecture)
    if record["architecture"] != architecture or record["hardware_profile"] != name or actual_name != name:
        raise ValueError("packaging profile does not match the final installer image")
    if record["profile_sha256"] != profile_hash or not re.fullmatch(r"sha256:[0-9a-f]{64}", record["source_image_id"]):
        raise ValueError("media provenance has an invalid profile or OCI digest")
    if type(record["qcow2_size"]) is not int or record["qcow2_size"] != qcow.stat().st_size or record["qcow2_sha256"] != digest(qcow):
        raise ValueError("installer qcow2 changed after its hardware provenance was recorded")
    return {
        "source_image_id": record["source_image_id"],
        "input_qcow2_sha256": record["qcow2_sha256"],
        "hardware_profile_sha256": profile_hash,
        "target_update_ref": origin,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    profile = sub.add_parser("profile")
    profile.add_argument("image")
    make = sub.add_parser("create")
    make.add_argument("image")
    make.add_argument("qcow", type=Path)
    make.add_argument("--expected-profile")
    check = sub.add_parser("validate")
    check.add_argument("qcow", type=Path)
    check.add_argument("architecture")
    check.add_argument("profile")
    args = parser.parse_args()
    try:
        if args.command == "profile":
            print(image_metadata(args.image)["hardware_profile"])
        elif args.command == "create":
            print(create(args.image, args.qcow, args.expected_profile))
        else:
            print(json.dumps(validate(args.qcow, args.architecture, args.profile)))
    except (OSError, ValueError, TypeError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"media provenance rejected: {error}") from error


if __name__ == "__main__":
    main()
