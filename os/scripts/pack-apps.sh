#!/usr/bin/env bash
# ---------------------------------------------------------------------------
# Pack every app that ships a `tilo-app.toml` into a signed `.tapp` and install
# it into the image-wide app store, so a fresh boot has a populated launcher
# without the user running anything.
#
# The tilolang packages the image's app set names are packed the same way and
# into the same store, so an app written in tilolang is installed exactly as a
# Rust one is; the tilolang runtime bundle they execute is baked beside the Tilo
# runtime first (tools/apps/tilolang_packages.sh, which the release's packing
# uses too).
#
# The point of doing it this way, rather than by copying binaries into
# /usr/bin: a preinstalled app goes through the *same* `tilo-app-package pack` +
# `app install` path a user's own package goes through, and ends up
# described by the same registry rows. Being preinstalled changes where the
# payload lives and nothing else — no extra grants, no trust bypass, no
# first-party branch anywhere in the launcher. The one difference the store
# has at all is that it is read-only, being inside the image.
#
# Envs:
#   REPO           repo root, holding apps/*/tilo-app.toml and, for the
#                  tilolang packages, apps/tl            [default: /build]
#   BIN_DIR        directory of built release binaries      [default: /out]
#   COHORT_APPS    the app directories this cohort ships, space separated; an
#                  app left out of the cohort is neither packed nor installed
#                  [default: every app with a built binary]
#   TAPP_DIR       install these already-verified release tapps instead of
#                  packing BIN_DIR (optional)
#   LANGUAGE_RUNTIME_PACKAGES
#                  where the image staged the full tapp of each language runtime
#                  its app set names, one directory per runtime; installed into
#                  STORE with its bundle under RUNTIME_ROOT
#                                          [default: <REPO>/language-runtime-packages]
#   EXPECTED_PUBKEY require every prebuilt tapp to use this publisher (64 hex)
#   STORE          app store root; becomes TILO_APPS_DATA_DIR
#                                          [default: /usr/share/tilo-apps]
#   STAGE          scratch for payload trees + .tapp files  [default: mktemp]
#   TILO_IMAGE_BUILD=1 pins the scratch path and registry install time to
#                  SOURCE_DATE_EPOCH for independently reproduced OS images,
#                  and requires RELEASE_BIN_DIR
#   RELEASE_BIN_DIR
#                  the directory holding the release `tilo-runtime` and
#                  `tilo-session` binaries this image ships; with
#                  TILO_IMAGE_BUILD=1 both must report in `--version` that they
#                  honour no developer environment overrides
#   IDENTITY_JSON  signing key; generated if absent    [default: $STAGE/id.json]
#   PUBKEY_OUT     write the signing pubkey here (optional)
#   RUNTIME_ID     the runtime build the apps in BIN_DIR were linked against,
#                  `tilo-runtime/<release>+native.<digest>`; stamped over each
#                  manifest's authored release (required unless TAPP_DIR)
#   PKG_BIN / INSTALL_BIN / BUNDLE_BIN / SHIM_BIN
#                  tool paths                        [default: $BIN_DIR/<name>]
#   REQUIRE_MIN    fail unless at least this many packages install [default: 1]
#   MAX_TAPP_BYTES refuse a larger archive; defaults to the canonical
#                  application-format ceiling (the byte count in
#                  crates/core/tilo-app-package/max-app-bytes, which the
#                  Rust package checks compile in) and may only be made stricter
#   BUDGET_DIR     the per-app size budgets: budget.toml plus raises/*.toml
#                  [default: tools/perf/tapp-size-budget beside this script]
#   APP_PLAN       the app set this image ships, as tools/apps/app_release.py's
#                  plan (the compile writes it, and a release's plan.json has the
#                  same shape). Its `tilolang` list is the packages under apps/tl
#                  this image installs: each is built here with `tilolang build`
#                  and signed with IDENTITY_JSON. A package the plan does not name
#                  is not installed                        [default: none]
#   TILOLANG_BIN   the `tilolang` CLI that builds and signs each package
#                  [default: <BIN_DIR>/../tilolang]
#   RUNTIME_ROOT   where runtime bundles ship, each at /<version>, which is where
#                  the launcher and `app` find them. The tilolang
#                  runtime bundle is baked beside the Tilo runtime before this
#                  runs (os/image/helpers/apps-payload.Containerfile), by the key
#                  that signs the runtimes    [default: /usr/lib/tilo-runtime]
#   TAPP_ARCH      the architecture the apps were built for, as budget.toml
#                  names it                                  [default: uname -m]
#   TAPP_BUDGET    `enforce` refuses an app over its budget; `report` names it
#                  and packs it (a build whose binaries are not the release
#                  profile the budgets measure)            [default: enforce]
#
# The store keeps each package once, as its installed tree and signed record
# (pkgs/<root>.pkg/). Whoever needs the archive itself rebuilds it from those
# (the dev VM daemon, crates/os/tilo-device-steps/src/cohort.rs): the same signed root
# and the same bytes, without a second copy of every app in the image.
#
# STORE is written at its *final* path on purpose: `app` records
# absolute payload paths in registry.toml, so staging it elsewhere and moving
# it afterwards would leave every row pointing at a directory that does not
# exist on the booted system.
#
# Exit status is non-zero if any app in the cohort fails to pack or install.
# An app outside COHORT_APPS is not considered at all; one in the cohort whose
# binary is absent from BIN_DIR is reported and skipped — that is the "not
# built for this image" case, and the caller decides whether that is
# acceptable via REQUIRE_MIN.
# ---------------------------------------------------------------------------
set -euo pipefail

REPO="${REPO:-/build}"
BIN_DIR="${BIN_DIR:-/out}"
STORE="${STORE:-/usr/share/tilo-apps}"
owned_stage=0
if [ -z "${STAGE:-}" ]; then
    if [ "${TILO_IMAGE_BUILD:-0}" = 1 ]; then
        STAGE=/tmp/tilo-image-app-pack-stage
        [ ! -e "$STAGE" ] || { printf 'image app stage already exists\n' >&2; exit 1; }
        [ -n "${SOURCE_DATE_EPOCH:-}" ] || { printf 'image app build needs SOURCE_DATE_EPOCH\n' >&2; exit 1; }
    else
        STAGE=$(mktemp -d)
    fi
    owned_stage=1
fi
# The default stage contains an ephemeral private publisher key. Remove it
# before this RUN commits a layer, including on failure. Explicit caller-owned
# stages remain the caller's responsibility and must never be deleted here.
cleanup_stage() {
    local status=$?
    if [ "$owned_stage" = 1 ]; then rm -rf -- "$STAGE"; fi
    exit "$status"
}
trap cleanup_stage EXIT
IDENTITY_JSON="${IDENTITY_JSON:-$STAGE/publisher.json}"
PUBKEY_OUT="${PUBKEY_OUT:-}"
PKG_BIN="${PKG_BIN:-$BIN_DIR/tilo-app-package}"
INSTALL_BIN="${INSTALL_BIN:-$BIN_DIR/app}"
BUNDLE_BIN="${BUNDLE_BIN:-$BIN_DIR/tilo-runtime-bundle}"
SHIM_BIN="${SHIM_BIN:-$BIN_DIR/tilo-cli-shim}"
COHORT_APPS="${COHORT_APPS:-}"
APP_PLAN="${APP_PLAN:-}"
TILOLANG_BIN="${TILOLANG_BIN:-$(dirname "$BIN_DIR")/tilolang}"
RUNTIME_ROOT="${RUNTIME_ROOT:-/usr/lib/tilo-runtime}"
TAPP_DIR="${TAPP_DIR:-}"
RUNTIME_ID="${RUNTIME_ID:-}"
EXPECTED_PUBKEY="${EXPECTED_PUBKEY:-}"
REQUIRE_MIN="${REQUIRE_MIN:-1}"
msg() { printf '[pack-apps] %s\n' "$*" >&2; }
die() { printf '[pack-apps] ERROR: %s\n' "$*" >&2; exit 1; }

SIZE_POLICY="$(dirname "${BASH_SOURCE[0]}")/../../crates/core/tilo-app-package/max-app-bytes"
POLICY_MAX_TAPP_BYTES="$(cat "$SIZE_POLICY" 2>/dev/null)" \
    || die "cannot read the application size policy at $SIZE_POLICY"
[[ "$POLICY_MAX_TAPP_BYTES" =~ ^[1-9][0-9]*$ ]] \
    || die "$SIZE_POLICY must hold a positive byte count"
MAX_TAPP_BYTES="${MAX_TAPP_BYTES:-$POLICY_MAX_TAPP_BYTES}"

[[ "$MAX_TAPP_BYTES" =~ ^[0-9]+$ ]] \
    || die "MAX_TAPP_BYTES must be an integer"
(( MAX_TAPP_BYTES <= POLICY_MAX_TAPP_BYTES )) \
    || die "MAX_TAPP_BYTES cannot exceed the $POLICY_MAX_TAPP_BYTES-byte application policy"

# --- per-app size budgets ---------------------------------------------------
# Each app's budget is far below the format ceiling above. Checking only the
# ceiling let an app grow fourfold and surface as "over 8 MB" when a whole
# layer failed; here the package that grew is named, with its size and its
# budget, the moment it is packed. tools/perf/tapp_size_ratchet.py reads the
# same files (budget.toml's [apps."<id>"] tables, plus every raise file's).
BUDGET_DIR="${BUDGET_DIR:-$(dirname "${BASH_SOURCE[0]}")/../../tools/perf/tapp-size-budget}"
TAPP_ARCH="${TAPP_ARCH:-$(uname -m)}"
TAPP_BUDGET="${TAPP_BUDGET:-enforce}"
case "$TAPP_BUDGET" in
    enforce|report) ;;
    *) die "TAPP_BUDGET must be enforce or report" ;;
esac
[ -f "$BUDGET_DIR/budget.toml" ] || die "no per-app size budgets at $BUDGET_DIR/budget.toml"

# The budget of package $1 on architecture $2 in bytes, raises included;
# nothing when the app has none (it is not in the default collection).
app_budget() {
    local files=("$BUDGET_DIR/budget.toml") raise
    for raise in "$BUDGET_DIR"/raises/*.toml; do
        [ -f "$raise" ] && files+=("$raise")
    done
    awk -v section="[apps.\"$1\"]" -v arch="$2" '
        FNR == 1 { base = (FILENAME ~ /budget\.toml$/); inside = 0 }
        {
            line = $0
            sub(/#.*/, "", line)
        }
        line ~ /^[[:space:]]*\[/ {
            gsub(/[[:space:]]/, "", line)
            inside = (line == section)
            next
        }
        inside && line ~ ("^[[:space:]]*" arch "[[:space:]]*=[[:space:]]*[0-9]+[[:space:]]*$") {
            value = line
            sub(/^[^=]*=[[:space:]]*/, "", value)
            if (base) { budget = value + 0; found = 1 } else { raised += value }
        }
        END { if (found) printf "%d\n", budget + raised }
    ' "${files[@]}"
}

# Hold package $2 ($3 bytes, named $1 in messages) to its budget. Prints the
# refusal and fails when it is over; a missing budget is reported, not refused.
check_budget() {
    local label=$1 id=$2 bytes=$3 budget
    budget="$(app_budget "$id" "$TAPP_ARCH")" || die "cannot read $BUDGET_DIR"
    if [ -z "$budget" ]; then
        msg "$label: $bytes bytes; no $TAPP_ARCH budget in $BUDGET_DIR/budget.toml"
        return 0
    fi
    if [ "$bytes" -le "$budget" ]; then
        return 0
    fi
    local over="$label: package is $bytes bytes, over its $TAPP_ARCH budget of $budget bytes (+$((bytes - budget))) in $BUDGET_DIR/budget.toml"
    if [ "$TAPP_BUDGET" = report ]; then
        msg "over budget (reported, not refused): $over"
        return 0
    fi
    printf '%s\n' "$over"
    return 1
}

for t in "$PKG_BIN" "$INSTALL_BIN" "$BUNDLE_BIN"; do
    [ -x "$t" ] || die "$t not found or not executable"
done

mkdir -p "$STAGE" "$STORE"
initial_rows="$(grep -c '^\[\[entry\]\]' "$STORE/registry.toml" 2>/dev/null || true)"

# --- the release binaries carry no developer overrides ----------------------
# An image may ship a daemon and session built without developer environment
# overrides (package_store::dev_env::DEV_ENV_OVERRIDES: on in a debug build or
# one with the `dev-overrides` feature, which the dev image sets). A development
# daemon lists its own device key beside the system's app publishers, and the
# system's Settings' grant in that state rests on a release daemon never doing
# so. The release daemon and session report in `--version` the state they were
# built with, and here, where an image is built, both are proved closed: the
# same step that holds system-app-publishers to the image signing key.
release_bin_reports_no_dev_overrides() {
    local bin="$1" report
    [ -x "$bin" ] || die "$bin not found or not executable"
    report=$("$bin" --version 2>&1) || die "$bin --version failed: $report"
    case " $report " in
        *" dev-overrides=true "*)
            die "$bin honours developer environment overrides, which no image may ship: $report"
            ;;
        *" dev-overrides=false "*) ;;
        *) die "$bin does not report its developer environment override state: $report" ;;
    esac
}
if [ "${TILO_IMAGE_BUILD:-0}" = 1 ]; then
    [ -n "${RELEASE_BIN_DIR:-}" ] \
        || die "TILO_IMAGE_BUILD=1 requires RELEASE_BIN_DIR, the directory holding the release tilo-runtime and tilo-session"
    release_bin_reports_no_dev_overrides "$RELEASE_BIN_DIR/tilo-runtime"
    release_bin_reports_no_dev_overrides "$RELEASE_BIN_DIR/tilo-session"
    msg "the release tilo-runtime and tilo-session report no developer environment overrides"
fi

# --- source-package signing identity ---------------------------------------
# The caller's IDENTITY_JSON when it names one, else minted here and discarded
# with the stage dir. The signature's job (binding manifest to payload during
# install) is done once the packages are unpacked into the store. The key's one
# trust is the store's list of the system's own app publishers (below), whose
# apps alone may ask for the system's settings. It does name every package: the publisher key is in the
# signed root, whose hash is the package id and the payload tree's directory
# name. So a key minted per build gives identical binaries new paths in every
# image; Build / OS dev passes one identity for all its builds instead
# (os/Containerfile).
# The publisher whose apps this image ships as its own, the one key whose
# packages may ask for the system's settings (package_store::system_settings):
# listed before any install reads it, and the store's own, not group- or
# world-writable, or the store refuses to read it. Nothing on a running system
# adds to it.
list_app_publisher() {
    local list="$STORE/system-app-publishers"
    mkdir -p "$STORE"
    grep -qxi "$1" "$list" 2>/dev/null || printf '%s\n' "${1,,}" >> "$list"
    chmod 0644 "$list"
}

prebuilt=0
if [ -n "$TAPP_DIR" ] && compgen -G "$TAPP_DIR/*.tapp" >/dev/null; then
    prebuilt=1
    PUBKEY=''
else
    if [ ! -f "$IDENTITY_JSON" ]; then
        msg "generating app-signing identity at $IDENTITY_JSON"
        "$BUNDLE_BIN" key generate --out "$IDENTITY_JSON"
    fi
    PUBKEY="$("$BUNDLE_BIN" key pubkey --identity "$IDENTITY_JSON")"
    [ -n "$PUBKEY" ] || die "could not read the signing pubkey"
    if [ -n "$EXPECTED_PUBKEY" ] && [ "${PUBKEY,,}" != "${EXPECTED_PUBKEY,,}" ]; then
        die "source-pack identity does not match EXPECTED_PUBKEY"
    fi
    [ -z "$PUBKEY_OUT" ] || { mkdir -p "$(dirname "$PUBKEY_OUT")"; printf '%s\n' "$PUBKEY" > "$PUBKEY_OUT"; }
    msg "signing as ed25519:$PUBKEY"
    list_app_publisher "$PUBKEY"
fi

# `app` writes a PATH shim per declared CLI command and needs the
# shim binary to copy. Without it a CLI package installs but its commands
# do not resolve, so point at it when it was built.
[ ! -x "$SHIM_BIN" ] || export TILO_CLI_SHIM_PATH="$SHIM_BIN"

# Each shim records the launcher to exec. Left to resolve on its own it
# would find the sibling of the `app` running here — a build-time
# path like /out/tilo-launcher that does not exist on the booted system, so
# every shimmed command would fail with "no such file". Name where the
# launcher will actually be.
export TILO_LAUNCHER_PATH="${TILO_LAUNCHER_PATH:-/usr/libexec/tilo/tilo-launcher}"

export TILO_APPS_DATA_DIR="$STORE"
# An image build has no device or identity, so each install below names the
# store it writes (`--offline-store`) and app makes the device cache's
# install change in its own process.

# --- language runtime packages ---------------------------------------------
# An app may run a script on a runtime's interpreter (`[entrypoint] runtime =
# "bun/1.4.5+bun"`): the image ships that runtime package with it, installed
# through the same `app` an app is, so the bundle the launcher mounts
# lands in RUNTIME_ROOT and the store records what provides it. The image
# builds each package from its pinned upstream release (os/Containerfile,
# tools/apps/runtime_packages.sh) and stages its full tapp here. The plan names
# which runtimes the app set needs, so the two cannot disagree; a runtime the
# plan names and nothing staged is a failed image, not a silently broken app.
runtime_shipped=()

# The runtime package `tools/apps/runtime_packages.sh` builds for the language runtime
# `name/version`, installed so the bundle lands where the launcher mounts it and the store records
# what provides it.
install_language_runtime() {
    local name=$1 version=$2 staged runtime_tapp
    staged="${LANGUAGE_RUNTIME_PACKAGES:-$REPO/language-runtime-packages}/$name"
    runtime_tapp=$(find "$staged" -maxdepth 1 -name '*.tapp' -print -quit 2>/dev/null || true)
    [ -n "$runtime_tapp" ] \
        || die "no $name runtime package staged at $staged, which an app of this set runs on ($name/$version)"
    if ! TILO_RUNTIME_BUNDLE_DIR="$RUNTIME_ROOT" \
            "$INSTALL_BIN" --offline-store "$STORE" install "$runtime_tapp" \
            --allow-self-signed --pinned \
            >"$STAGE/runtime-$name.install.log" 2>&1; then
        die "installing the $name runtime package failed — $(tail -3 "$STAGE/runtime-$name.install.log" | tr '\n' ' ')"
    fi
    [ -f "$RUNTIME_ROOT/$version/bundle.toml" ] \
        || die "the $name runtime package installed no bundle at $RUNTIME_ROOT/$version"
    runtime_shipped+=("$name/$version")
}

# The language runtimes a package's own manifest names, as `name<TAB>version` rows: what the app
# runs on beside the Tilo runtime, which the image bakes itself.
language_runtimes_of() {
    "$PKG_BIN" inspect "$1" 2>/dev/null | python3 -c '
import re, sys, tomllib
text = sys.stdin.read()
marker = "--- manifest.toml ---"
if marker not in text:
    sys.exit(0)
# `inspect` prints the payload after the manifest: its size, then its files.
manifest = tomllib.loads(re.split(r"\n(?:payload-size: |--- payload \()", text.split(marker, 1)[1], maxsplit=1)[0])
names = set(manifest.get("package", {}).get("optional-runtimes", []))
entry = manifest.get("entrypoint", {}).get("runtime", "")
if entry:
    names.add(entry)
for runtime in sorted(names):
    name, _, version = runtime.partition("/")
    if name not in ("tilo-runtime", "tilolang"):
        print("\t".join([name, version]))
'
}

# One rule for every app, planned or prebuilt: install the runtimes it names before it, so no app
# ships into a device that cannot run it.
ship_app_runtimes() {
    local tapp=$1 name version shipped
    while IFS=$'\t' read -r name version; do
        [ -n "$name" ] || continue
        case " ${runtime_shipped[*]} " in
            *" $name/$version "*) continue ;;
        esac
        install_language_runtime "$name" "$version"
    done < <(language_runtimes_of "$tapp")
}

if [ -n "$APP_PLAN" ]; then
    runtime_rows=$(python3 - "$APP_PLAN" <<'PY'
import json, sys
plan = json.load(open(sys.argv[1], encoding="utf-8"))
for runtime in sorted(set(plan.get("runtimes", []))):
    name, _, version = runtime.partition("/")
    if name not in ("tilo-runtime", "tilolang"):
        print("\t".join([name, version]))
PY
) || die "cannot read the runtimes of $APP_PLAN"
    while IFS=$'\t' read -r runtime_name runtime_version; do
        [ -n "$runtime_name" ] || continue
        install_language_runtime "$runtime_name" "$runtime_version"
    done <<<"$runtime_rows"
fi

# --- pack + install every manifest -----------------------------------------
shipped=(); missing=(); failed=()

if [ "$prebuilt" = 1 ]; then
    # A package that uses other apps pins their modules and leaves them out, and an image has no
    # registry to fetch them from: each app installs after the apps it uses (its `[uses]`).
    install_order=$(python3 -I "$(dirname "${BASH_SOURCE[0]}")/../../tools/apps/tapp_install_order.py" \
        "$TAPP_DIR"/*.tapp) || die "cannot read the manifests of $TAPP_DIR"
    mapfile -t prebuilt_tapps <<<"$install_order"
    for tapp in "${prebuilt_tapps[@]}"; do
        tapp_bytes=$(wc -c < "$tapp")
        if [ "$tapp_bytes" -gt "$MAX_TAPP_BYTES" ]; then
            failed+=("$(basename "$tapp"): $tapp_bytes bytes exceeds $MAX_TAPP_BYTES")
            continue
        fi
        if ! "$PKG_BIN" verify "$tapp" >"$STAGE/$(basename "$tapp").verify.log" 2>&1; then
            failed+=("$(basename "$tapp"): signature or content verification failed")
            continue
        fi
        package_details=$("$PKG_BIN" inspect "$tapp")
        budget_id=$(printf '%s\n' "$package_details" \
            | sed -n 's/^id  *= *"\([^"]*\)".*/\1/p' | head -1)
        if [ -n "$budget_id" ] && ! over=$(check_budget "$(basename "$tapp")" "$budget_id" "$tapp_bytes"); then
            failed+=("$over")
            continue
        fi
        package_pubkey=$(printf '%s\n' "$package_details" \
            | sed -n 's/^identity  *= *"ed25519:\([0-9a-fA-F]\{64\}\)".*/\1/p' \
            | head -1)
        [ -n "$package_pubkey" ] \
            || { failed+=("$(basename "$tapp"): publisher identity is missing"); continue; }
        if [ -z "$PUBKEY" ]; then
            PUBKEY=$package_pubkey
            list_app_publisher "$PUBKEY"
        elif [ "$PUBKEY" != "$package_pubkey" ]; then
            failed+=("$(basename "$tapp"): collection mixes publisher identities")
            continue
        fi
        ship_app_runtimes "$tapp"
        if ! "$INSTALL_BIN" --offline-store "$STORE" install "$tapp" --allow-self-signed \
                >"$STAGE/$(basename "$tapp").install.log" 2>&1; then
            failed+=("$(basename "$tapp"): install failed")
            continue
        fi
        shipped+=("$(basename "$tapp")")
    done
    [ -z "$PUBKEY_OUT" ] || { mkdir -p "$(dirname "$PUBKEY_OUT")"; printf '%s\n' "$PUBKEY" > "$PUBKEY_OUT"; }
    if [ -n "$EXPECTED_PUBKEY" ] && [ "${PUBKEY,,}" != "${EXPECTED_PUBKEY,,}" ]; then
        die "prebuilt collection publisher does not match EXPECTED_PUBKEY"
    fi
else

[[ "$RUNTIME_ID" == */*+native.* ]] \
    || die "RUNTIME_ID must name the runtime build the apps link (tilo-runtime/<release>+native.<digest>)"

for manifest in "$REPO"/apps/*/tilo-app.toml; do
    app="$(basename "$(dirname "$manifest")")"
    if [ -n "$COHORT_APPS" ] && [[ " $COHORT_APPS " != *" $app "* ]]; then continue; fi
    [ -e "$manifest" ] || continue

    id="$(sed -n 's/^id  *= *"\([^"]*\)".*/\1/p' "$manifest" | head -1)"
    entry_bin="$(sed -n 's/^bin  *= *"\([^"]*\)".*/\1/p' "$manifest" | head -1)"
    [ -n "$id" ] || { failed+=("$app: no [package].id"); continue; }
    [ -n "$entry_bin" ] || { failed+=("$app: no [entrypoint].bin"); continue; }

    # The manifest names the path the binary takes *inside* the payload;
    # its basename is the cargo binary name in BIN_DIR.
    built="$BIN_DIR/$(basename "$entry_bin")"
    if [ ! -x "$built" ]; then
        missing+=("$app ($id): no binary at $built")
        continue
    fi
    # An image built without the browser (TILO_WITH_BROWSER=0) ships no Chromium engine
    # runtime, and an app that requires it would install as an
    # app whose runtime is missing: it is left out like the Browser itself.
    if [ "${TILO_WITH_BROWSER:-1}" = 0 ] && grep -Eq '^(optional-)?runtimes *=.*-chromium"' "$manifest"; then
        missing+=("$app ($id): pins the Chromium engine runtime this image is built without")
        continue
    fi

    payload="$STAGE/payload/$id"
    rm -rf "$payload"
    mkdir -p "$payload/$(dirname "$entry_bin")"
    cp "$built" "$payload/$entry_bin"
    chmod 755 "$payload/$entry_bin"
    # The app's compiled surface ships at the payload root, as the release
    # packages stage it (dist/apps/package-apps.sh): the shell decides a
    # workspace's writes of the app against it and names it in the app's own.
    if [ -f "$(dirname "$manifest")/surface.json" ]; then
        install -pm 0644 "$(dirname "$manifest")/surface.json" "$payload/surface.json"
    fi
    # `tilo-app-package pack` refuses a manifest whose publisher.identity disagrees
    # with the signing key, so stamp this build's pubkey into a copy. The
    # committed manifest is never modified.
    staged_manifest="$STAGE/manifest-$id.toml"
    sed "s|^\(identity  *= *\)\"ed25519:[0-9a-fA-F]*\"|\1\"ed25519:$PUBKEY\"|" \
        "$manifest" > "$staged_manifest"
    grep -q "ed25519:$PUBKEY" "$staged_manifest" \
        || { failed+=("$app ($id): could not stamp publisher identity"); continue; }
    # The binary links this exact runtime build, so the package names it,
    # not just the release the manifest was written for.
    "$(dirname "${BASH_SOURCE[0]}")/stamp-runtime.sh" "$staged_manifest" "$RUNTIME_ID" \
        || { failed+=("$app ($id): could not stamp runtime $RUNTIME_ID"); continue; }

    tapp="$STAGE/$id.tapp"
    if ! "$PKG_BIN" pack \
            --manifest "$staged_manifest" \
            --payload "$payload" \
            --output "$tapp" \
            --identity "$IDENTITY_JSON" >"$STAGE/$id.pack.log" 2>&1; then
        failed+=("$app ($id): pack failed — $(tail -3 "$STAGE/$id.pack.log" | tr '\n' ' ')")
        continue
    fi

    tapp_bytes="$(stat -c %s "$tapp")"
    # The app's own budget first: it names what grew long before the ceiling.
    if ! over=$(check_budget "$app ($id)" "$id" "$tapp_bytes"); then
        failed+=("$over")
        continue
    fi
    if [ "$tapp_bytes" -gt "$MAX_TAPP_BYTES" ]; then
        failed+=("$app ($id): package is $tapp_bytes bytes; limit is $MAX_TAPP_BYTES")
        continue
    fi

    # Verify against the key we just signed with, so a mis-signed package
    # fails here rather than silently at first launch.
    if ! "$PKG_BIN" verify --trusted-key "$PUBKEY" "$tapp" >"$STAGE/$id.verify.log" 2>&1; then
        failed+=("$app ($id): verify failed — $(tail -3 "$STAGE/$id.verify.log" | tr '\n' ' ')")
        continue
    fi

    # Self-signed is what this is: the image publisher signed it, and no
    # third-party attestor vouched for it. Saying so explicitly is honest,
    # and it is the same flag a user passes for their own local package. The
    # runtimes it names go in first, as for any package.
    ship_app_runtimes "$tapp"
    if ! "$INSTALL_BIN" --offline-store "$STORE" install "$tapp" --allow-self-signed \
            >"$STAGE/$id.install.log" 2>&1; then
        failed+=("$app ($id): install failed — $(tail -3 "$STAGE/$id.install.log" | tr '\n' ' ')")
        continue
    fi

    if [ -n "${TAPP_OUT:-}" ]; then
        [ -n "$COHORT_APPS" ] && [[ "$COHORT_APPS" != *" "* ]] \
            || die "TAPP_OUT requires a single-app cohort"
        cp "$tapp" "$TAPP_OUT"
    fi
    shipped+=("$id ($tapp_bytes bytes)")
done

# --- tilolang packages ------------------------------------------------------
# An app written in tilolang is a package under apps/tl, which the release plans
# with the Rust apps under the same collection (tools/apps/app_release.py): the
# plan's `tilolang` list is the image's tilolang app set, so a package the set
# does not name is not installed. Each is compiled, staged and signed here by
# `tilolang build` and installed through the same `app` a Rust tapp is.
# They execute the tilolang runtime bundle, which this image baked beside the Tilo
# runtime before this packing ran: `app` refuses a package whose runtime
# is absent, so it is already in place when the first package installs.
if [ -n "$APP_PLAN" ]; then
    [ -f "$APP_PLAN" ] || die "no app plan at $APP_PLAN"
    tilolang_entries=()
    tilolang_rows=$(python3 - "$APP_PLAN" <<'PY'
import json, sys
plan = json.load(open(sys.argv[1], encoding="utf-8"))
for app in plan.get("tilolang", []):
    print("\t".join([app["app"], app["dir"], app["id"], app["version"], app["runtime"]]))
PY
) || die "cannot read the tilolang packages of $APP_PLAN"
    while IFS=$'\t' read -r tl_name tl_dir tl_id tl_version tl_runtime; do
        [ -n "$tl_name" ] || continue
        if [ -n "$COHORT_APPS" ] && [[ " $COHORT_APPS " != *" $tl_name "* ]]; then continue; fi
        tilolang_entries+=("$tl_name"$'\t'"$tl_dir"$'\t'"$tl_id"$'\t'"$tl_version"$'\t'"$tl_runtime")
    done <<<"$tilolang_rows"
    if [ "${#tilolang_entries[@]}" -ne 0 ]; then
        # The package build is the release's own (tools/apps/tilolang_packages.sh);
        # the runtime they execute was baked beside the Tilo runtime before this
        # ran, and `app` refuses a package whose runtime is absent.
        # shellcheck source=/dev/null
        . "$(dirname "${BASH_SOURCE[0]}")/../../tools/apps/tilolang_packages.sh"
        [ -x "$TILOLANG_BIN" ] || die "$TILOLANG_BIN not found or not executable"
        mkdir -p "$STAGE/tilolang"
        for tl_entry in "${tilolang_entries[@]}"; do
            IFS=$'\t' read -r tl_name tl_dir tl_id tl_version tl_runtime <<<"$tl_entry"
            if ! tilolang_build_package "$TILOLANG_BIN" "$REPO" "$tl_dir" "$tl_name" \
                    "$STAGE/tilolang" "$IDENTITY_JSON" "$tl_version" "$RUNTIME_ID" "$tl_id"; then
                failed+=("$tl_name ($tl_id): build failed")
                continue
            fi
            tl_tapp="$STAGE/tilolang/$tl_name.tapp"
            tl_tapp_bytes="$(stat -c %s "$tl_tapp")"
            if ! over=$(check_budget "$tl_name ($tl_id)" "$tl_id" "$tl_tapp_bytes"); then
                failed+=("$over")
                continue
            fi
            if [ "$tl_tapp_bytes" -gt "$MAX_TAPP_BYTES" ]; then
                failed+=("$tl_name ($tl_id): package is $tl_tapp_bytes bytes; limit is $MAX_TAPP_BYTES")
                continue
            fi
            if ! "$PKG_BIN" verify --trusted-key "$PUBKEY" "$tl_tapp" \
                    >"$STAGE/$tl_id.verify.log" 2>&1; then
                failed+=("$tl_name ($tl_id): verify failed — $(tail -3 "$STAGE/$tl_id.verify.log" | tr '\n' ' ')")
                continue
            fi
            ship_app_runtimes "$tl_tapp"
            if ! "$INSTALL_BIN" --offline-store "$STORE" install "$tl_tapp" --allow-self-signed \
                    >"$STAGE/$tl_id.install.log" 2>&1; then
                failed+=("$tl_name ($tl_id): install failed — $(tail -3 "$STAGE/$tl_id.install.log" | tr '\n' ' ')")
                continue
            fi
            if [ -n "${TAPP_OUT:-}" ]; then
                [ -n "$COHORT_APPS" ] && [[ "$COHORT_APPS" != *" "* ]] \
                    || die "TAPP_OUT requires a single-app cohort"
                cp "$tl_tapp" "$TAPP_OUT"
            fi
            shipped+=("$tl_id ($tl_tapp_bytes bytes)")
        done
    fi
fi
fi

# --- report ----------------------------------------------------------------
msg "shipped ${#shipped[@]} size-guarded package(s) into $STORE"
for r in ${runtime_shipped[@]+"${runtime_shipped[@]}"}; do msg "installed runtime $r"; done
for m in ${missing[@]+"${missing[@]}"}; do msg "  skipped: $m"; done
for f in ${failed[@]+"${failed[@]}"};  do msg "  FAILED:  $f"; done

if [ "${#failed[@]}" -ne 0 ]; then
    die "${#failed[@]} package(s) failed to pack or install (see above)"
fi
if [ "${#shipped[@]}" -lt "$REQUIRE_MIN" ]; then
    die "only ${#shipped[@]} package(s) installed, expected at least $REQUIRE_MIN"
fi

# The trees are materialised and the image's store is read-only: it never
# installs again, so the installer's content store, staging and writer lock
# would only double the payload bytes in the image.
rm -rf -- "$STORE/content" "$STORE/tmp" "$STORE/.lock"

# The registry is what the launcher reads; an empty one means an empty
# palette, which is the failure this whole step exists to prevent.
[ -s "$STORE/registry.toml" ] || die "$STORE/registry.toml is missing or empty"
rows="$(grep -c '^\[\[entry\]\]' "$STORE/registry.toml" || true)"
expected_rows=$((initial_rows + ${#shipped[@]} + ${#runtime_shipped[@]}))
[ "$rows" = "$expected_rows" ] \
    || die "registry has $rows row(s), expected $initial_rows existing + ${#shipped[@]} apps + ${#runtime_shipped[@]} runtimes installed"
msg "registry.toml lists $rows package(s)"

# The image's apps alone may change every setting: its list of its own app
# publishers names the key it signed them with and no other, so no key a
# development session or another build listed reaches a release.
if [ -n "$PUBKEY" ]; then
    listed=$(grep -v '^[[:space:]]*\(#\|$\)' "$STORE/system-app-publishers" 2>/dev/null || true)
    [ "$listed" = "${PUBKEY,,}" ] \
        || die "$STORE/system-app-publishers must list only the app publisher ed25519:${PUBKEY,,}, and lists: $(tr '\n' ' ' <<<"$listed")"
    msg "system-app-publishers lists only the app publisher ed25519:${PUBKEY,,}"
fi

# Every runtime build a shipped app pins -- the Browser's engine, and the
# tilolang runtime every tilolang package names -- must ship with the image at
# that exact version, or the app boots into "not installed". The check reads the
# installed manifests, so no list of runtimes is kept beside the apps.
STORE="$STORE" RUNTIME_ROOT="$RUNTIME_ROOT" BUNDLE_BIN="$BUNDLE_BIN" \
    "$(dirname "${BASH_SOURCE[0]}")/check-shipped-runtimes.sh" \
    || die "an app pins a runtime build the image does not ship"
