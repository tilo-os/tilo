#!/usr/bin/env bash
# An image may lay in a daemon and session built without developer environment overrides
# (package_store::dev_env::DEV_ENV_OVERRIDES: on in a debug build or one with the `dev-overrides`
# feature, which the dev image sets). A development daemon lists its own device key beside the
# system's app publishers, and the system Settings' grant in a development state rests on a
# release image never shipping one.
#
# The daemon also reports `daemon-dev-seat`, its `--dev` mode: a build with it serves app builds
# under development, which found records and attach surfaces an installed package never declared.
# That mode is compiled out without the same gate, and no image may ship a daemon reporting it.
#
# `tilo-identity`'s `throwaway-test-identity` makes a build honour `TILO_TEST_PLATFORM` (a device
# claiming Tilo OS) and mint throwaway identities. The dev-overrides features forward it, but a
# build can enable the feature alone, which the developer-override token does not show, so the
# string is read from the bytes too.
#
# Each binary prints the state it was built with in `--version` and carries the same token as
# data, so this reads it from the bytes the image lays in rather than running them beside the
# image, where the desktop's libraries are not. The compiled tree is what
# `os/image/build-layer.sh compose` lays the desktop's programs from. A missing binary, or one
# carrying neither token, fails: nothing proves what that build is.
#
#   check-release-binaries.sh COMPILED_TREE
#
# Exit status: 0 both binaries are release builds; 1 anything else.
set -euo pipefail

dir=${1:?usage: check-release-binaries.sh COMPILED_TREE}
[[ $dir == /* ]] || { printf 'COMPILED_TREE must be an absolute path, not %s\n' "$dir" >&2; exit 2; }

for bin in tilo-runtime tilo-session; do
    path=$dir/$bin
    [ -f "$path" ] || {
        printf '%s is missing, so nothing proves it honours no developer environment overrides\n' "$path" >&2
        exit 1
    }
    if grep -a -q 'TILO_TEST_PLATFORM' "$path"; then
        printf '%s honours the test platform override, which no image may ship\n' "$path" >&2
        exit 1
    fi
    if grep -a -q 'dev-overrides=true' "$path"; then
        printf '%s honours developer environment overrides, which no image may ship\n' "$path" >&2
        exit 1
    fi
    grep -a -q 'dev-overrides=false' "$path" || {
        printf '%s does not report its developer environment override state\n' "$path" >&2
        exit 1
    }
    if [ "$bin" = tilo-runtime ]; then
        if grep -a -q 'daemon-dev-seat=true' "$path"; then
            printf '%s has the daemon dev mode, which no image may ship\n' "$path" >&2
            exit 1
        fi
        grep -a -q 'daemon-dev-seat=false' "$path" || {
            printf '%s does not report its daemon dev mode state\n' "$path" >&2
            exit 1
        }
    fi
done

printf '[check-release-binaries] %s and %s honour no developer environment overrides\n' \
    "$dir/tilo-runtime" "$dir/tilo-session" >&2
