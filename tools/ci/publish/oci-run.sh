#!/usr/bin/env bash
# Run a command inside the image an OCI archive holds, the way a job would run in it: an image
# test between building and publishing, with no daemon. Exits with the command's status.
#
# usage: oci-run.sh ARCHIVE COMMAND [ARG]...
#
# Runs in the buildah image, like oci-build.sh. The command runs with the image's user,
# environment and working directory.
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/build-lib.sh"
archive=${1:?usage: oci-run.sh ARCHIVE COMMAND [ARG]...}
shift
(($#)) || die 'no command'
# Import the archive into a fresh store to exercise the published layers.
# The VM supports the same overlay driver as oci-build.sh. With vfs every
# layer copies the entire parent, including the Fedora build toolchain.
use_buildah buildah-run "${TILO_BUILDAH_DRIVER:-overlay}"
started=$SECONDS
container=$(b from --quiet "oci-archive:$archive")
trap 'b rm "$container" >/dev/null 2>&1 || true' EXIT
printf 'Imported %s for verification in %ss (%s)\n' "$archive" "$((SECONDS - started))" "$STORAGE_DRIVER" >&2
b run "$container" -- "$@"
