#!/usr/bin/env bash
# Keep the standalone entry point and the same isolated runner as the OS suites.
set -euo pipefail
exec python3 -I "$(dirname -- "${BASH_SOURCE[0]}")/ci/suites.py" security "$@"
