#!/usr/bin/env bash
# Build dependencies in the disposable ARM assembler VM.
set -euo pipefail
packages=(bc bison flex gcc make dtc swig python3-devel python3-pyelftools
          python3-setuptools gnutls-devel openssl-devel-engine)
# These are named packages. Skip group metadata and let DNF switch
# mirrors if a transfer stays below 256 KiB/s for ten seconds.
rpm -q "${packages[@]}" >/dev/null 2>&1 ||
  dnf install -y --repo=fedora --repo=updates \
    --setopt=install_weak_deps=False --setopt=optional_metadata_types= \
    --setopt=minrate=262144 --setopt=timeout=10 "${packages[@]}" >/dev/null
