#!/usr/bin/env python3
"""Read-only installer and OS release checks for the operator, before pushing a tag."""

import argparse
from collections import defaultdict
from fnmatch import fnmatchcase
import json
import re
from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/ci"))
from suites import expand_matrix, matrix_rows


def checks():
    """Every check of t.toml by name, its matrix expanded."""
    found = {}
    for check in tomllib.loads((ROOT / "t.toml").read_text())["check"]:
        for values in matrix_rows(ROOT, check):
            def expand(text):
                return expand_matrix(text, values)

            # t overlays each matching matrix rule before expanding variables.
            job = check.copy()
            for rule in check.get("matrix", {}).get("set", []):
                if all(values.get(key) == value for key, value in rule["when"].items()):
                    job.update({key: value for key, value in rule.items() if key != "when"})
            found[expand(job["name"])] = {
                **job,
                **{field: [expand(item) for item in job.get(field, [])]
                   for field in ("requires", "secrets", "id_token") if field in job},
                "needs": [expand(need) for need in job.get("needs", [])],
                "on": [expand(trigger) for trigger in job.get("on", [])],
                "run": expand(job.get("run", "")),
            }
    return found


def release_jobs(jobs, reference):
    """Include required dependencies even when they have no tag trigger."""
    if reference.startswith("tag:vos-"):
        # OS publication is dispatched explicitly. Its per-board jobs have
        # different destinations and grants from the multi-architecture index.
        pending = [name for name, job in jobs.items()
                   if (name == "publish-os-release" or name.startswith("publish-os-release-"))
                   and "dispatch" in job["on"]]
        if "publish-os-release" not in pending:
            raise ValueError("OS publication job missing")
    else:
        pending = [name for name, job in jobs.items()
                   if any(fnmatchcase(reference, trigger) for trigger in job["on"] if trigger.startswith("tag:"))]
        if "publish-site-downloads" not in pending:
            raise ValueError("installer tag does not trigger site publication")
    selected = {}
    while pending:
        name = pending.pop()
        if name not in selected:
            selected[name] = jobs[name]
            pending.extend(jobs[name]["needs"])
    return selected


def signing_labels(job, reference, config, issues):
    """t grants credentials for the repository and ref, then intersects the worker labels."""
    labels = set()
    for key in job.get("secrets", []):
        rules = [s for s in config.get("secret", []) if s["name"] == key]
        for rule in rules:
            if rule.get("repos") and "tilo" not in rule["repos"]:
                continue
            if any(ref.startswith("tag:") and fnmatchcase(reference, ref) for ref in rule.get("refs", [])):
                labels.update(rule.get("nodes") or ["release"])
                break
        else:
            reason = "not granted to tilo on this tag" if rules else "missing"
            issues.append(f"{reason}: {key}")
    for audience in job.get("id_token", []):
        for rule in config.get("oidc", {}).get("audiences", []):
            if rule["name"] != audience:
                continue
            # t audience rules support only a trailing wildcard.
            if any(reference.startswith(ref[:-1]) if ref.endswith("*") else reference == ref
                   for ref in rule["refs"] if ref.startswith("tag:")):
                labels.update(rule.get("nodes", []))
                break
        else:
            issues.append(f"identity token unavailable for {audience}")
    return labels


def requirements(job):
    required = set(job.get("requires", [])) - {"arch=any"}
    if "arch=arm64" in required:
        required.remove("arch=arm64")
        required.add("arch=aarch64")
    if not any(item.startswith("os=") for item in required):
        required.add("os=linux")
    # t puts stored Linux secrets in a guest even when the job does not
    # request one. An identity token alone keeps the declared isolation.
    if job.get("isolation") == "vm" or ("os=linux" in required and job.get("secrets")):
        required.add("vm")
    elif job.get("isolation") == "nested":
        required.add("user_namespaces")
    return required


def eligible(caps, required, labels):
    provided = {f'os={caps["os"]}', f'arch={caps["arch"]}', *caps["devices"], *caps["labels"]}
    for feature in ("vm", "user_namespaces"):
        if caps.get(feature):
            provided.add(feature)
    return required <= provided and labels.issubset(caps["labels"])


def blockers(jobs, nodes, reference, config):
    """Explain scheduling and grant problems. Never include server values in diagnostics."""
    problems = defaultdict(set)
    healthy = [node["caps"] for node in nodes if node["health"] == "healthy"]
    for name, job in jobs.items():
        issues = []
        required = requirements(job)
        labels = signing_labels(job, reference, config, issues) if config is not None else set()
        if not any(eligible(caps, required, labels) for caps in healthy):
            reason = "no healthy worker for " + " ".join(sorted(required))
            if labels:
                reason += " with the required signing labels"
            issues.append(reason)
        for reason in issues:
            problems[reason].add(name)
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server-config-stdin", action="store_true",
                        help="also check grants in the t server TOML supplied on standard input")
    parser.add_argument("--os-tag", metavar="vos-YYYY.MM.DD.N",
                        help="check the OS index and model publishers instead of the installer")
    args = parser.parse_args()
    if args.os_tag is not None and not re.fullmatch(r"vos-[0-9]{4}\.[0-9]{2}\.[0-9]{2}\.[0-9]+", args.os_tag):
        parser.error("use an OS release tag such as vos-2026.12.21.2")
    tag = args.os_tag or subprocess.check_output(
        ["bash", "-c", 'source tools/ci/imager-release/version.sh && echo "$TILO_INSTALLER_RELEASE_TAG"'],
        cwd=ROOT, text=True, stdin=subprocess.DEVNULL).strip()
    reference = f"tag:{tag}"
    jobs = release_jobs(checks(), reference)
    nodes = json.loads(subprocess.check_output(
        ["t", "status", "--json"], cwd=ROOT, stdin=subprocess.DEVNULL))["nodes"]
    used = subprocess.check_output(["git", "ls-remote", "--refs", "origin", f"refs/tags/{tag}"],
                                   cwd=ROOT, stdin=subprocess.DEVNULL)
    product = "OS" if args.os_tag else "installer"
    print(f"{tag} · {len(jobs)} {product} checks")
    if used:
        if args.os_tag:
            print("This tag already exists. Choose a new attempt number for a new build.")
        else:
            print("This tag already exists. Choose a new version in apps/imager/Cargo.toml and Cargo.lock.")
    if not args.server_config_stdin:
        print("Grants unchecked. An operator can supply --server-config-stdin.")
    try:
        config = tomllib.load(sys.stdin.buffer) if args.server_config_stdin else None
        problems = blockers(jobs, nodes, reference, config)
    except (ValueError, KeyError, TypeError, AttributeError):
        # TOML decoder diagnostics can quote lines of the server configuration.
        print("Cannot read t server configuration or worker capabilities.", file=sys.stderr)
        return 2
    for reason, names in sorted(problems.items()):
        print(f"{reason} — {', '.join(sorted(names))}")
    if problems or used or config is None:
        return 1
    print("Tag unused. Worker and grant checks passed. Credentials and packages still need verification.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
