#!/usr/bin/env python3
"""Check and stage one immutable CI target in a live installer's writable /var.

The host side of the transport: the live installer applies the same checks
compiled, in tilo-installer-offline-target (crates/os/install-helpers).

This checks transport integrity, not release authority. The normal transport
still requires the running installer to verify signatures and SLSA provenance.
Explicit --development checks a separate unsigned dev-image schema and its
content-bound source/flavour labels; CI run authority is a separate host check.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil

# One image repository: the public registry, or the forge's private registry for
# board images that carry private firmware.
REPOSITORY = re.compile(
    r"(?:registry\.tilo\.so/tilo/|code\.tilo\.so/tilo/)[a-z0-9]+(?:[._-][a-z0-9]+)*\Z")
# The OCI config architecture each target architecture names.
OCI_ARCHITECTURE = {"x86_64": "amd64", "aarch64": "arm64"}
TAG = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}\Z")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}\Z")
IMAGE = {"application/vnd.oci.image.manifest.v1+json",
         "application/vnd.docker.distribution.manifest.v2+json"}
MAX_BYTES = 50 * 1024**3
MAX_BLOBS = 500
DEV_UKI = "target-uki.efi"
MAX_UKI_BYTES = 1024**3


def require(condition, message):
    if not condition:
        raise ValueError(message)


def bounded_json(path, limit=1024 * 1024):
    require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= limit,
            f"missing or oversized {path.name}")
    return json.loads(path.read_bytes())


def blob_path(layout, digest):
    require(isinstance(digest, str) and DIGEST.fullmatch(digest), "invalid OCI blob digest")
    return layout / "blobs" / "sha256" / digest.removeprefix("sha256:")


def verify(directory, *, development=False):
    require(directory.is_dir() and not directory.is_symlink(), "target transport is not a directory")
    entries = {item.name for item in directory.iterdir()}
    # A split-kernel development target carries the UKI the CI runner built
    # from its kernel; the VM installer checks its payload against the image.
    require(entries == {"oci", "target.json"}
            or (development and entries == {"oci", "target.json", DEV_UKI}),
            "target transport has unexpected root entries")
    if DEV_UKI in entries:
        uki = directory / DEV_UKI
        require(uki.is_file() and not uki.is_symlink() and 0 < uki.stat().st_size <= MAX_UKI_BYTES,
                "development target UKI is missing, unsafe or oversized")
    metadata = bounded_json(directory / "target.json", 16384)
    fields = {"schema", "repository", "target_digest", "architecture", "hardware_profile",
              "update_origin"}
    if development:
        fields |= {"source_revision", "ci_run_id"}
    require(isinstance(metadata, dict) and set(metadata) == fields
            and all(isinstance(value, str) for value in metadata.values()),
            "target metadata fields differ")
    expected_schema = "tilo.installer-dev-target.v1" if development else "tilo.installer-offline-target.v1"
    repository = metadata["repository"]
    origin = metadata["update_origin"]
    profile = metadata["hardware_profile"]
    require(metadata["schema"] == expected_schema
            and REPOSITORY.fullmatch(repository) is not None
            and DIGEST.fullmatch(metadata["target_digest"]) is not None
            and metadata["architecture"] in OCI_ARCHITECTURE
            and (profile == "generic" or (
                metadata["architecture"] == "aarch64"
                and (profile == "lenovo-83ed" if development else
                     (profile == "lenovo-83ed" and repository == "code.tilo.so/tilo/tilo")
                     or (profile in ("lenovo-21n1-lcd", "lenovo-21n1-oled", "dell-xps13-9345")
                         and repository == "registry.tilo.so/tilo/tilo"))))
            and origin.startswith(repository + ":")
            and TAG.fullmatch(origin.removeprefix(repository + ":")) is not None,
            "target metadata does not pin a supported CI image")
    if development:
        # The commit its image names, or none: the server image's build reads no Git.
        require(re.fullmatch(r"(?:[0-9a-f]{40})?", metadata["source_revision"])
                and re.fullmatch(r"[1-9][0-9]*", metadata["ci_run_id"]),
                "development target source or CI run identity is invalid")
    layout = directory / "oci"
    require(layout.is_dir() and not layout.is_symlink()
            and {item.name for item in layout.iterdir()} == {"oci-layout", "index.json", "blobs"},
            "OCI layout entries differ")
    require(bounded_json(layout / "oci-layout", 256) == {"imageLayoutVersion": "1.0.0"},
            "unsupported OCI layout")
    index = bounded_json(layout / "index.json")
    require(index.get("schemaVersion") == 2 and isinstance(index.get("manifests"), list)
            and 1 <= len(index["manifests"]) <= 16,
            "OCI layout must name bounded image and signature manifests")
    target = [row for row in index["manifests"]
              if row.get("digest") == metadata["target_digest"]]
    require(len(target) == 1 and target[0].get("mediaType") in IMAGE
            and isinstance(target[0].get("annotations"), dict)
            and (target[0]["annotations"].get("org.opencontainers.image.ref.name") == "target"
                 if development else target[0]["annotations"].get("kind") == "dev.cosignproject.cosign/image"),
            "OCI index does not uniquely name the pinned target")
    if development:
        require(len(index["manifests"]) == 1,
                "development transport must contain only the selected image")
    refs = []
    for descriptor in index["manifests"]:
        require(descriptor.get("mediaType") in IMAGE,
                "OCI index has an unsupported descriptor")
        manifest = bounded_json(blob_path(layout, descriptor["digest"]))
        require(manifest.get("schemaVersion") == 2 and manifest.get("mediaType") in IMAGE
                and isinstance(manifest.get("config"), dict)
                and isinstance(manifest.get("layers"), list),
                "OCI image manifest is invalid")
        if descriptor is target[0]:
            require(manifest["layers"], "target image has no layers")
            config = bounded_json(blob_path(layout, manifest["config"].get("digest")))
            require(config.get("architecture") == OCI_ARCHITECTURE[metadata["architecture"]]
                    and config.get("os") == "linux",
                    "target OCI config is not the declared Linux architecture")
            if development:
                labels = config.get("config", {}).get("Labels", {})
                flavour = labels.get("sh.tilo.image.flavour")
                revision = labels.get("org.opencontainers.image.revision")
                # A dev image's build names its commit; the server image's build
                # reads no history (its cache is commit-free), so its digest
                # binds the build and its revision label is empty.
                require((flavour == "dev" and bool(revision) and revision == metadata["source_revision"])
                        or (flavour == "server"
                            and revision in (None, "", metadata["source_revision"])),
                        "development target source or flavour label differs")
        refs.extend([descriptor, manifest["config"], *manifest["layers"]])
    require(len(refs) <= MAX_BLOBS, "too many OCI blobs")
    expected = set()
    total = 0
    for row in refs:
        digest = row.get("digest")
        path = blob_path(layout, digest)
        require(path.is_file() and not path.is_symlink()
                and type(row.get("size")) is int and row["size"] > 0
                and path.stat().st_size == row["size"], "OCI blob size differs")
        total += row["size"]
        require(total <= MAX_BYTES, "offline target exceeds the size limit")
        with path.open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        require("sha256:" + actual == digest, "OCI blob digest differs")
        expected.add(path.name)
    blobs = layout / "blobs"
    require(blobs.is_dir() and not blobs.is_symlink()
            and {item.name for item in blobs.iterdir()} == {"sha256"}, "OCI blob tree differs")
    digest_dir = blobs / "sha256"
    require(digest_dir.is_dir() and not digest_dir.is_symlink(), "OCI digest directory is unsafe")
    names = {item.name for item in digest_dir.iterdir()}
    require(names == expected, "OCI blob tree has missing or extra content")
    return metadata


def install(source, destination, *, development=False):
    metadata = verify(source, development=development)
    require(not destination.exists() and not destination.is_symlink(),
            "offline target destination already exists")
    require(destination.parent.is_dir() and not destination.parent.is_symlink(),
            "offline target parent is unsafe")
    tmp = destination.with_name(destination.name + ".partial")
    require(not tmp.exists() and not tmp.is_symlink(), "partial target destination exists")
    try:
        shutil.copytree(source, tmp, symlinks=False)
        verify(tmp, development=development)
        for root, dirs, files in os.walk(tmp):
            os.chmod(root, 0o700)
            for name in files:
                os.chmod(Path(root) / name, 0o600)
        tmp.rename(destination)
    except BaseException:
        if tmp.exists():
            shutil.rmtree(tmp)
        raise
    return metadata


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    check = sub.add_parser("verify")
    check.add_argument("source", type=Path)
    check.add_argument("--development", action="store_true",
                       help="check a CI development transport; does not verify release authority")
    copy = sub.add_parser("install")
    copy.add_argument("source", type=Path)
    copy.add_argument("destination", type=Path)
    copy.add_argument("--development", action="store_true")
    args = parser.parse_args()
    try:
        result = (verify(args.source, development=args.development) if args.command == "verify"
                  else install(args.source, args.destination, development=args.development))
    except (OSError, ValueError, TypeError, KeyError) as error:
        parser.exit(1, f"installer offline target rejected: {error}\n")
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
