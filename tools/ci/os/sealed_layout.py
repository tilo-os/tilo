"""Transfer a sealed image between VMs without repacking its unchanged filesystem."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import oci_layers as oci


def restore(parent, built, out):
    """Keep the installed config and history verbatim. A fragment composition would
    regenerate both and could split a layer, changing the installed image's identity."""
    base, base_config = oci.image_of_layout(parent)
    manifest, config = oci.image_of_layout(built)
    prefix = base_config["rootfs"]["diff_ids"]
    ids = config["rootfs"]["diff_ids"]
    if len(base["layers"]) != len(prefix) or len(manifest["layers"]) != len(ids):
        oci.die("layer count differs from the image config")
    if ids[:len(prefix)] != prefix:
        oci.die(f"{built} does not extend {parent}")

    # Export skips every diff ID present in the parent, even a repeated empty layer.
    inherited = dict(zip(prefix, base["layers"]))
    oci.link_blob(built, out, manifest["config"]["digest"], copy=True)
    for i, diff_id in enumerate(ids):
        layer = manifest["layers"][i]
        if diff_id in inherited:
            layer = inherited[diff_id]
            oci.link_blob(parent, out, layer["digest"], copy=True)
        elif layer["mediaType"] in oci.UNCOMPRESSED:
            src = oci.blob_path(built, layer["digest"])
            digest, size = oci.gzip_blob(src, out, diff_id)
            layer = {"mediaType": oci.LAYER_GZIP, "digest": digest, "size": size}
        else:
            oci.link_blob(built, out, layer["digest"], copy=True)
        manifest["layers"][i] = layer
    digest, size = oci.put_blob(out, oci.canonical(manifest))
    oci.write_layout(out, {"mediaType": oci.MANIFEST, "digest": digest, "size": size})
    return digest


if __name__ == "__main__":
    image, parent, scratch, out = sys.argv[1:]
    oci.cmd_export(image, parent, scratch)
    print(restore(parent, scratch, out))
