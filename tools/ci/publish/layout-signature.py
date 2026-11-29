#!/usr/bin/env python3
"""Attach a Cosign signature to an image in an OCI layout, as `cosign save` lays it out.

    layout-signature.py LAYOUT DIGEST PAYLOAD SIGNATURE

LAYOUT holds the image DIGEST (as `skopeo copy` writes it). PAYLOAD and SIGNATURE are what
oci-sign.sh made: the simple-signing payload naming the repository and DIGEST, and its base64
signature. The image's index entry is marked as Cosign's image and a signature manifest is
added beside it, so `cosign verify --local-image LAYOUT` and the installer's offline check read
it as they read a saved release, with no registry.
"""
import hashlib
import json
from pathlib import Path
import sys

SIMPLE_SIGNING = "application/vnd.dev.cosign.simplesigning.v1+json"
MANIFEST = "application/vnd.oci.image.manifest.v1+json"
CONFIG = "application/vnd.oci.image.config.v1+json"


def fail(message):
    sys.exit(f"layout-signature.py: {message}")


def blob(layout, data):
    digest = hashlib.sha256(data).hexdigest()
    (layout / "blobs/sha256" / digest).write_bytes(data)
    return {"digest": f"sha256:{digest}", "size": len(data)}


def main():
    if len(sys.argv) != 5:
        fail("usage: layout-signature.py LAYOUT DIGEST PAYLOAD SIGNATURE")
    layout, digest = Path(sys.argv[1]), sys.argv[2]
    payload = Path(sys.argv[3]).read_bytes()
    signature = Path(sys.argv[4]).read_text().strip()
    critical = json.loads(payload).get("critical", {})
    if critical.get("image", {}).get("docker-manifest-digest") != digest:
        fail(f"the signature's payload is not over {digest}")
    index_path = layout / "index.json"
    index = json.loads(index_path.read_text())
    targets = [row for row in index["manifests"] if row.get("digest") == digest]
    if len(index["manifests"]) != 1 or len(targets) != 1:
        fail(f"{layout} must hold the one image {digest}")
    target = targets[0]
    target["annotations"] = {"kind": "dev.cosignproject.cosign/image"}

    layer = {"mediaType": SIMPLE_SIGNING, **blob(layout, payload),
             "annotations": {"dev.cosignproject.cosign/signature": signature}}
    config = json.dumps({
        "architecture": "", "os": "", "config": {},
        "rootfs": {"type": "layers", "diff_ids": [layer["digest"]]},
    }, separators=(",", ":")).encode()
    manifest = json.dumps({
        "schemaVersion": 2, "mediaType": MANIFEST,
        "config": {"mediaType": CONFIG, **blob(layout, config)},
        "layers": [layer],
    }, separators=(",", ":")).encode()
    index["manifests"].append({"mediaType": MANIFEST, **blob(layout, manifest),
                               "annotations": {"kind": "dev.cosignproject.cosign/sigs"}})
    index_path.write_text(json.dumps(index, separators=(",", ":")) + "\n")


if __name__ == "__main__":
    main()
