#!/usr/bin/env bash
# Build dependencies in the disposable ARM assembler VM.
set -euo pipefail
packages=(bc bison flex gcc make dtc swig python3-devel python3-pyelftools
          python3-setuptools gnutls-devel openssl-devel-engine)
rpm -q "${packages[@]}" >/dev/null 2>&1 ||
  dnf install -y --setopt=install_weak_deps=False "${packages[@]}" >/dev/null
