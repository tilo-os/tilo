"""Choose the signed OS carried by both installer downloads and internal bundles."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

PIN = Path(__file__).with_name("installer-target.json")
REPOSITORY = "registry.tilo.so/tilo/tilo"
ARCHES = ("aarch64", "x86_64")
TRUST = "unsigned-live-signed-target"


def unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("duplicate field in installer metadata")
    return obj


def read(path):
    return json.loads(path.read_text(), object_pairs_hook=unique)


def load_pin(path):
    return validate(read(path))


def validate(pin):
    if pin is None:
        return None
    if not isinstance(pin, dict) or set(pin) != {"index", "source_revision", "generation", *ARCHES}:
        raise ValueError("expected a release index, both children, generation and source revision")
    if type(pin["generation"]) is not int or pin["generation"] < 1:
        raise ValueError("expected a positive OS generation")
    revision = pin["source_revision"]
    if not isinstance(revision, str) or not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("expected a full OS source revision")
    digests = [pin[key] for key in ("index", *ARCHES)]
    if not all(isinstance(d, str) and re.fullmatch("sha256:[0-9a-f]{64}", d)
               for d in digests) or len(set(digests)) != 3:
        raise ValueError("expected distinct immutable index and child digests")
    return pin


def from_receipts(root):
    """Generate a candidate for review. Verification still happens during prepare."""
    pin = {}
    for part in ("index", *ARCHES):
        record = read(root / part / "receipt.json")
        if (not isinstance(record, dict) or record.get("schemaVersion") != 3
                or record.get("repository") != REPOSITORY or record.get("signed") is not True
                or record.get("existing") or not isinstance(record.get("tags"), list)
                or not record["tags"] or not isinstance(record["tags"][0], str)):
            raise ValueError(f"expected a signed public OS receipt for {part}")
        if part == "index":
            match = re.fullmatch(r"gen([1-9][0-9]*)", record["tags"][0])
            if not match:
                raise ValueError("index receipt has no generation")
            pin.update(generation=int(match[1]), source_revision=record.get("sourceRevision"))
        elif (record["tags"][0] != f"gen{pin['generation']}-{part}"
              or record.get("sourceRevision") != pin["source_revision"]):
            raise ValueError(f"{part} receipt differs from the published index")
        pin[part] = record.get("digest")
    return validate(pin)


def target(pin, arch):
    return dict(repository=REPOSITORY, target_digest=pin[arch], architecture=arch,
                hardware_profile="generic", update_origin=f"{REPOSITORY}:gen{pin['generation']}")


def prepare(pin, arch, root):
    root.mkdir(parents=True, exist_ok=True)
    if pin is None:
        if (root / "target").exists():
            raise ValueError("unexpected offline target in development build")
        print("No published OS selected. Only disposable VM media can be built.")
    else:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "github-path"
            env = dict(os.environ, RUNNER_TEMP=tmp, GITHUB_PATH=str(path),
                       TILO_GITHUB_ASSET_CACHE="/target/signing-tools", TILO_ASSET_OFFLINE="1",
                       TILO_EXPECTED_OS_SOURCE_REVISION=pin["source_revision"])
            subprocess.run(["bash", "os/dev/install-cached-cosign.sh"], env=env, check=True)
            env["PATH"] = path.read_text().strip() + os.pathsep + env["PATH"]
            subprocess.run(["bash", "os/dev/prepare-ci-installer-target.sh", "generic",
                            f"{REPOSITORY}@{pin[arch]}", root / "target",
                            f"{REPOSITORY}@{pin['index']}", arch], env=env, check=True)
    (root / "selection.json").write_text(json.dumps(pin, sort_keys=True) + "\n")
    select(pin, arch, root)


def select(pin, arch, root):
    if load_pin(root / "selection.json") != pin:
        raise ValueError("installer was prepared for a different release")
    if pin is None:
        return ""
    directory = root / "target"
    if read(directory / "target.json") != dict(target(pin, arch), schema="tilo.installer-offline-target.v1"):
        raise ValueError(f"{arch} offline transport differs from the reviewed OS release")
    return str(directory)


def check(pin, root):
    if pin is None:
        raise ValueError("cannot sign VM-only media. Select a published OS in installer-target.json")
    for arch in ARCHES:
        source = read(root / arch / "source.json")
        if (source.get("architecture") != arch or source.get("trust") != TRUST
                or source.get("target") != target(pin, arch)
                or source.get("os_release") != pin):
            raise ValueError(f"{arch} installer does not carry the reviewed OS release")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("prepare", "select", "check", "from-receipts"))
    parser.add_argument("root", type=Path)
    parser.add_argument("--arch", choices=ARCHES)
    args = parser.parse_args()
    try:
        if args.action == "from-receipts":
            print(json.dumps(from_receipts(args.root), indent=2, sort_keys=True))
            raise SystemExit(0)
        pin = load_pin(PIN)
        if args.action == "check":
            check(pin, args.root)
        elif not args.arch:
            parser.error("--arch is required")
        elif args.action == "prepare":
            prepare(pin, args.arch, args.root)
        else:
            print(select(pin, args.arch, args.root))
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
