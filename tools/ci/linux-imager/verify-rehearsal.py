"""Bind Linux's USB-free installation offer to the native round trip for this catalog."""
import json
import sys
from pathlib import Path


def verify(arch, tag, catalog_path, evidence):
    catalog = json.loads(catalog_path.read_bytes())
    releases = [entry for entry in catalog["releases"]
                if entry.get("purpose") == "tilo-internal-installer" and entry["arch"] == arch]
    if catalog["tag"] != tag or len(releases) != 1 or releases[0]["release_id"] != tag:
        raise SystemExit(f"Expected one {arch} internal installer for {tag}")
    inputs = json.loads((evidence / "01-inputs.json").read_bytes())
    verdict = json.loads((evidence / "verdict.json").read_bytes())
    if (inputs["architecture"] != arch or inputs["release_tag"] != tag
            or inputs["manifest_sha256"] != releases[0]["manifest_sha256"]):
        raise SystemExit("The rehearsed bundle does not match this Linux package")
    if (inputs["scenario"] != "round-trip" or verdict["scenario"] != "round-trip"
            or verdict["phase"] != "done" or verdict["exit_status"] != 0):
        raise SystemExit("The USB-free round trip did not finish successfully")


if __name__ == "__main__":
    verify(sys.argv[1], sys.argv[2], Path(sys.argv[3]), Path(sys.argv[4]))
