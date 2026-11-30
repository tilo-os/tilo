#!/usr/bin/env bash
# Build selected apps in one Cargo invocation and emit independently installable
# tapps plus a machine-readable collection index.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
native_arch=$(uname -m)
# Use the same audited flags for compilation and the subsequently signed ISA
# declaration. ELF machine checks below independently reject a wrong-arch payload.
CARGO_ENCODED_RUSTFLAGS=$(python3 "$repo_root/tools/apps/app_package_isa.py" flags \
    --root "$repo_root" --arch "$native_arch")
export CARGO_ENCODED_RUSTFLAGS
# TILO_APP_RUNTIME_ONLY=1 (with TILO_APP_COMPILE_ONLY=1) compiles what every selection shares, the
# runtime and its engines in the default collection's graph, and the packing tools, but no app.
runtime_only=${TILO_APP_RUNTIME_ONLY:-}
case $runtime_only in
    '') apps=${TILO_RELEASE_APPS:?space-separated app directory names are required} ;;
    1)
        [[ ${TILO_APP_COMPILE_ONLY:-} == 1 && -z ${TILO_RELEASE_APPS:-} && -z ${TILO_APP_PREBUILT:-} ]] || {
            printf 'TILO_APP_RUNTIME_ONLY compiles (TILO_APP_COMPILE_ONLY=1) no app (no TILO_RELEASE_APPS)\n' >&2
            exit 2
        }
        apps= ;;
    *) printf 'TILO_APP_RUNTIME_ONLY must be 1 or unset\n' >&2; exit 2 ;;
esac
out=${TILO_APP_RELEASE_OUT:-$repo_root/dist/app-release}
identity=${TAPP_PUBLISHER_IDENTITY_FILE:-}
runtime_identity=${RUNTIME_BUNDLE_IDENTITY_FILE:-}
source_epoch=${SOURCE_DATE_EPOCH:-0}
[[ $source_epoch =~ ^[0-9]+$ ]] || {
    printf 'SOURCE_DATE_EPOCH must be a non-negative integer\n' >&2
    exit 2
}
# The same byte count the Rust package checks compile in.
size_policy=$repo_root/crates/core/tilo-app-package/max-app-bytes
policy_max_tapp_bytes=$(<"$size_policy")
[[ $policy_max_tapp_bytes =~ ^[1-9][0-9]*$ ]] \
    || { printf '%s must hold a positive byte count\n' "$size_policy" >&2; exit 1; }
max_tapp_bytes=${MAX_TAPP_BYTES:-$policy_max_tapp_bytes}
[[ $max_tapp_bytes =~ ^[0-9]+$ ]] \
    || { printf 'MAX_TAPP_BYTES must be an integer\n' >&2; exit 1; }
(( max_tapp_bytes <= policy_max_tapp_bytes )) \
    || { printf 'MAX_TAPP_BYTES cannot exceed the %s-byte app policy\n' "$policy_max_tapp_bytes" >&2; exit 1; }
target_dir=$(realpath -m "${CARGO_TARGET_DIR:-$repo_root/target}")
# A directory with what an earlier compile-only run built (release/ with tilo-app-package and
# tilo-runtime-bundle, thin-app/ with the apps, the runtime and its engines): package and sign
# those without compiling, so the signing step runs no build script or compiler.
prebuilt=${TILO_APP_PREBUILT:-}
if [[ -n $prebuilt ]]; then
    [[ ${TILO_APP_COMPILE_ONLY:-} != 1 ]] \
        || { printf 'TILO_APP_PREBUILT and TILO_APP_COMPILE_ONLY exclude each other\n' >&2; exit 2; }
    target_dir=$(realpath -e "$prebuilt")
fi
# One app's failure never blocks the release: an app that does not compile, or whose tapp is
# over its size budget, is named in `failed-apps` beside the tree it built, and the signing
# run carries that list into the release so the publication skips that app alone. A row is
# `<name><TAB><reason>`, the name being the app's in the collection (`tl-chat`).
failed_file=$target_dir/failed-apps
[[ -n $prebuilt ]] || rm -f "$failed_file"
# The profile the packing tools (tilo-app-package, tilo-runtime-bundle) are built with. A release
# builds them optimised; the size checks take `dev`, which
# packs the same bytes and builds in seconds where an optimised link takes minutes.
tools_profile=${TILO_APP_TOOLS_PROFILE:-release}
case $tools_profile in
    release) tools_dir=release ;;
    dev) tools_dir=debug ;;
    *) printf 'TILO_APP_TOOLS_PROFILE must be release or dev\n' >&2; exit 2 ;;
esac
release_dir=$target_dir/$tools_dir
thin_app_dir=$target_dir/thin-app
# TILO_APP_TOOLS_BUILT=1: the packing tools are already in $release_dir, built by an earlier run,
# so none is built.
tools_built=${TILO_APP_TOOLS_BUILT:-}
case $tools_built in
    '') ;;
    1)
        for tool in tilo-app-package tilo-runtime-bundle; do
            [[ -x $release_dir/$tool ]] \
                || { printf 'TILO_APP_TOOLS_BUILT: %s is not built\n' "$release_dir/$tool" >&2; exit 2; }
        done ;;
    *) printf 'TILO_APP_TOOLS_BUILT must be 1 or unset\n' >&2; exit 2 ;;
esac

out=$(realpath -m "$out")
[[ $out != / && $out != "$repo_root" ]] || {
    printf 'refusing unsafe TILO_APP_RELEASE_OUT: %s\n' "$out" >&2
    exit 1
}
cursor=$out
while [[ $cursor != / ]]; do
    [[ ! -L $cursor ]] || {
        printf 'refusing symlinked TILO_APP_RELEASE_OUT component: %s\n' "$cursor" >&2
        exit 1
    }
    cursor=$(dirname "$cursor")
done
mkdir -p "$out/tapp" "$out/work"
find "$out" -mindepth 1 -depth -delete
mkdir -p "$out/tapp" "$out/work"

# Drop the apps named in the `failed-apps` file $1 from the plan, and from its package list,
# so nothing after the packing loops names a tapp that was never made.
drop_failed_apps() {
    [[ -s $1 ]] || return 0
    python3 - "$1" "$plan" <<'PY'
import json, pathlib, sys
failed = {line.split("\t", 1)[0] for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line}
path = pathlib.Path(sys.argv[2])
plan = json.loads(path.read_text())
plan["catalog"] = [app for app in plan["catalog"] if app["name"] not in failed]
plan["packages"] = [app["package"] for app in plan["catalog"] if app.get("kind") == "native"]
plan["tilolang"] = [app for app in plan.get("tilolang", []) if app["app"] not in failed]
plan["apps"] = [app["name"] for app in plan["catalog"]]
plan["count"] = len(plan["apps"])
path.write_text(json.dumps(plan, indent=2) + "\n")
PY
}

# The signing run packages from the compile's tree: the apps its `failed-apps` names did not
# build, so it names none of them in its plan. Its own per-app failures are added below.
failed_apps=()
if [[ -n $prebuilt && -s $failed_file ]]; then
    mapfile -t failed_apps < "$failed_file"
    apps=$(printf '%s\n' "$apps" | tr ' ' '\n' \
        | awk -F'\t' 'NR == FNR { failed[$1]; next } !($1 in failed)' "$failed_file" - \
        | tr '\n' ' ')
    apps=${apps% }
    [[ -n ${apps// /} ]] || {
        printf 'every app of this run failed to build: the release has nothing to package\n' >&2
        exit 1
    }
fi

plan="$out/plan.json"
if [[ $runtime_only == 1 ]]; then
    printf '{"packages": [], "catalog": []}\n' > "$plan"
else
    python3 "$repo_root/tools/apps/app_release.py" --apps "$apps" > "$plan"
fi
if [[ -n ${TILO_APP_RELEASE_SOURCE:-} ]]; then
    [[ ${TILO_APP_RELEASE_SEQUENCE:-} =~ ^[1-9][0-9]*$ ]] || {
        printf 'TILO_APP_RELEASE_SEQUENCE must be a positive integer\n' >&2
        exit 2
    }
    python3 "$repo_root/tools/apps/dev_app_versions.py" --root "$repo_root" \
        --source "$TILO_APP_RELEASE_SOURCE" --sequence "$TILO_APP_RELEASE_SEQUENCE" \
        --stable --plan "$plan"
elif [[ -n ${TILO_APP_DEV_SOURCE:-} ]]; then
    python3 "$repo_root/tools/apps/dev_app_versions.py" --root "$repo_root" \
        --source "$TILO_APP_DEV_SOURCE" --plan "$plan"
fi
mapfile -t packages < <(jq -r '.packages[]' "$plan")
# A tilolang package runs on the tilolang runtime bundle, whose binary is a thin app binary of
# the same graph the selection builds: naming it here builds it with the runtime's libraries.
tilolang_apps=$(jq -r '.tilolang | length' "$plan")
if (( tilolang_apps > 0 )); then
    packages+=(tilolang-process)
fi
runtime_plan="$out/runtime-plan.json"
python3 "$repo_root/tools/apps/app_release.py" --collection default > "$runtime_plan"
mapfile -t runtime_packages < <(jq -r '.packages[]' "$runtime_plan")
# The language runtimes the selected apps name (`optional-runtimes`): each runtime package
# carries the SDK's native part, so an app imports it from the runtime instead of shipping it.
mapfile -t language_runtimes < <(jq -r '.runtimes[]? | split("/")[0]' "$plan" | sort -u)
sdk_packages=()
for language_runtime in "${language_runtimes[@]}"; do
    case "$language_runtime" in
        bun) sdk_packages+=(-p tilo-sdk-node-native) ;;
        python) sdk_packages+=(-p tilo-sdk-python-native) ;;
    esac
done
[[ ${#sdk_packages[@]} == 0 ]] || sdk_packages+=(-p tilo-automerge-isolate)
if [[ -z $prebuilt ]]; then
# A compile that only reads the apps (TILO_APP_SKIP_TOOLS=1 with TILO_APP_COMPILE_ONLY, the
# app-binaries check) packs nothing, so it needs no packing tools.
if [[ ${TILO_APP_SKIP_TOOLS:-} != 1 && $tools_built != 1 ]]; then
    (cd "$repo_root" && cargo build --profile "$tools_profile" --locked \
        -p tilo-app-package-cli -p tilo-runtime-bundle "${sdk_packages[@]}")
    if (( tilolang_apps > 0 )); then
        # `tilolang build` stages, packs and signs each package's tapp; `tilolang-std`
        # compiles the standard library the tilolang runtime bundle carries.
        (cd "$repo_root" && cargo build --profile "$tools_profile" --locked \
            -p tilolang-cli --bin tilolang -p tilolang --bin tilolang-std)
    fi
fi
# The Rust dylib ABI includes dependency crate hashes and Cargo unifies
# features across the selected graph.  Always resolve the shared runtime against
# the complete default collection, even when only a few changed tapps will be
# emitted below.  This makes the runtime root independent of the partial app
# selection and therefore safe to combine with unchanged tapps.
# One Cargo graph for every selected app: a Rust dylib's symbols include crate hashes, so apps
# resolved apart can expect different runtimes. When that graph fails, one app or its own
# library is the usual cause and the others are fine: rebuild each app alone to find the ones
# that fail, and release the rest. The shared runtime and engines build with no app at all; if
# that fails, every app shares the failure and nothing is released.
thin_build() {
    INCLUDE_PACKAGES="${runtime_packages[*]}" BUILD_PACKAGES="$1" \
        BUILD_RUNTIME_ONLY="$runtime_only" "$repo_root/os/scripts/build-thin-apps.sh"
}
if thin_build "${packages[*]}"; then
    :
elif [[ $runtime_only == 1 ]]; then
    printf 'the shared runtime did not compile: nothing is released\n' >&2
    exit 1
else
    # The shared runtime and engines, with every app of the collection out of the graph: if
    # this fails, the failure is shared and nothing is released.
    INCLUDE_PACKAGES="${runtime_packages[*]}" EXCLUDE_PACKAGES="${runtime_packages[*]}" \
        BUILD_RUNTIME_ONLY=1 "$repo_root/os/scripts/build-thin-apps.sh" \
        || { printf 'the shared runtime or an engine library did not compile: nothing is released\n' >&2; exit 1; }
    native_apps=$(jq '[.catalog[] | select(.kind == "native")] | length' "$plan")
    for package in "${packages[@]}"; do
        thin_build "$package" && continue
        name=$(jq -r --arg package "$package" \
            '[.catalog[] | select(.package == $package) | .name][0] // empty' "$plan")
        [[ -n $name ]] || {
            printf 'the build of %s failed, and it is not an app: nothing is released\n' "$package" >&2
            exit 1
        }
        printf 'app %s does not compile; it is not released this time\n' "$name" >&2
        failed_apps+=("$name"$'\t'"its compile failed")
    done
    (( ${#failed_apps[@]} > 0 )) || {
        printf 'the joint app build failed, but every app builds alone: nothing is released\n' >&2
        exit 1
    }
    (( ${#failed_apps[@]} < native_apps || tilolang_apps > 0 )) || {
        printf 'every app of this run failed to compile: nothing is released\n' >&2
        exit 1
    }
    printf '%s\n' "${failed_apps[@]}" > "$failed_file"
    drop_failed_apps "$failed_file"
fi
fi
[[ $runtime_only != 1 ]] || exit 0
mapfile -t app_binaries < <(
    jq -r --arg root "$thin_app_dir" \
        '.catalog[] | select(.kind == "native") | $root + "/" + .binary' "$plan"
)
# A selection of tilolang apps alone (`--input apps=tl-chat`) compiles no native app binary.
(( ${#app_binaries[@]} == 0 )) || "$repo_root/os/scripts/verify-elf-hardening.sh" "${app_binaries[@]}"
# Compiling needs no publisher identity; a caller can build here and sign in a
# second invocation, whose Cargo builds are then already fresh.
[[ ${TILO_APP_COMPILE_ONLY:-} != 1 ]] || exit 0
[[ ${TILO_APP_SKIP_TOOLS:-} != 1 ]] \
    || { printf 'TILO_APP_SKIP_TOOLS needs TILO_APP_COMPILE_ONLY: packing needs the tools\n' >&2; exit 2; }

runtime_release=$(jq -er '[.catalog[].runtime] | unique | if length == 1 then .[0] else error("apps require different runtimes") end | sub("^tilo-runtime/"; "")' "$plan")
[[ $runtime_release =~ ^[0-9A-Za-z][0-9A-Za-z._-]*$ ]]
if [[ -z $runtime_identity ]]; then
    runtime_identity="$out/work/runtime-publisher.json"
    "$release_dir/tilo-runtime-bundle" key generate --out "$runtime_identity"
fi
runtime_dylib="$thin_app_dir/libruntime_dylib.so"
rust_libstd=$(find "$(rustc --print target-libdir)" -maxdepth 1 -name 'libstd-*.so' -print -quit)
[[ -f $runtime_dylib && -f $rust_libstd ]]
# The runtime engines build-thin-apps.sh built with this runtime, whichever
# apps were selected: each is signed beside the runtime, which is
# what makes the runtime id cover it, and only its app loads it.
[[ -f $thin_app_dir/runtime-engines ]] || {
    printf 'build-thin-apps.sh left no runtime engine list in %s\n' "$thin_app_dir" >&2
    exit 1
}
runtime_engines=()
while IFS= read -r engine; do
    [[ $engine =~ ^lib[a-z0-9_]+\.so$ && -f $thin_app_dir/$engine ]] || {
        printf 'runtime engine %s is not a built library in %s\n' "$engine" "$thin_app_dir" >&2
        exit 1
    }
    runtime_engines+=("$thin_app_dir/$engine")
done < "$thin_app_dir/runtime-engines"
# The default SDK also serves settings's native keyboard-map dependency.
# Include this fixed platform root for every selection: using only the emitted
# apps' dependencies would change the SDK identity for a partial release.
keyboard_libdir=$(pkg-config --variable=libdir xkbcommon)
keyboard_library="$keyboard_libdir/libxkbcommon.so.0"
[[ -n $keyboard_libdir && -f $keyboard_library ]] || {
    printf 'default SDK keyboard library is missing: %s\n' "$keyboard_library" >&2
    exit 1
}
# Every retained SDK owns the product catalog its apps were compiled against.
# Prepare verified bytes before signing; checkout cache paths are not available
# inside an installed app's private namespace.
runtime_fonts="$out/work/fonts"
python3 "$repo_root/tools/font-catalog.py" prepare \
    "$repo_root/crates/ui/ui-core/assets/fonts" "$runtime_fonts" --scope product
# Keep the public runtime and publisher key under the root the app release
# checks transport and assemble-collection.sh consumes. Private identities stay
# in work/ (or the caller's external identity files), outside that root.
OUT_DIR="$out/runtime" RUNTIME_RELEASE="$runtime_release" FROM=/ \
    VERSION_OUT="$out/work/runtime-version" \
    SOURCE_DATE_EPOCH="$source_epoch" \
    ARCH="$(uname -m)" IDENTITY_JSON="$runtime_identity" \
    BUNDLE_BIN="$release_dir/tilo-runtime-bundle" \
    FONT_CATALOG_ROOT="$runtime_fonts" \
    EXTRA_LIBS="$runtime_dylib ${runtime_engines[*]} $rust_libstd $keyboard_library" \
    "$repo_root/os/scripts/bake-runtime-bundle.sh"
# Every app below links this exact runtime build and names it.
runtime_version=$(<"$out/work/runtime-version")
runtime_id="tilo-runtime/$runtime_version"
"$repo_root/os/scripts/verify-runtime-bundle-closure.sh" \
    "$out/runtime/tilo-runtime/$runtime_version" "${app_binaries[@]}"

if [[ -z $identity ]]; then
    identity="$out/work/publisher.json"
    "$release_dir/tilo-runtime-bundle" key generate --out "$identity"
fi
pubkey=$("$release_dir/tilo-runtime-bundle" key pubkey --identity "$identity")
[[ $pubkey =~ ^[0-9a-fA-F]{64}$ ]]
# Capture the public trust inputs from this signing invocation. These are not
# inferred later from a downloaded package, and private identities stay in work/.
runtime_pubkey=$("$release_dir/tilo-runtime-bundle" key pubkey --identity "$runtime_identity")
[[ $runtime_pubkey =~ ^[0-9a-fA-F]{64}$ ]]
python3 - "$out/work/receipt-signers.json" "$pubkey" "$runtime_pubkey" <<'PY'
import json, pathlib, sys
pathlib.Path(sys.argv[1]).write_text(json.dumps({
    "app_publisher": sys.argv[2].lower(), "runtime_publisher": sys.argv[3].lower(),
}) + "\n")
PY

while IFS=$'\t' read -r name package binary id version manifest; do
    built="$thin_app_dir/$binary"
    [[ -x $built ]] || { printf 'missing app binary: %s\n' "$built" >&2; exit 1; }
    payload="$out/work/payload-$name"
    # The manifest is staged in a directory of its own with the app's
    # search/*.ftl beside it: the packer joins their keywords and tag line
    # into the signed manifest from the directory the manifest is in.
    staged_dir="$out/work/manifest-$name"
    staged_manifest="$staged_dir/tilo-app.toml"
    mkdir -p "$payload/bin" "$staged_dir"
    app_dir="$repo_root/$(dirname "$manifest")"
    if [[ -d $app_dir/search ]]; then
        rm -rf "$staged_dir/search"
        cp -R "$app_dir/search" "$staged_dir/search"
    fi
    # The Store's gallery shows the screenshots the package carries.
    if [[ -d $app_dir/screenshots ]]; then
        mkdir -p "$payload/screenshots"
        find "$app_dir/screenshots" -maxdepth 1 -type f \
            \( -iname '*.png' -o -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.webp' \) \
            -exec install -pm 0644 -t "$payload/screenshots" {} +
    fi
    install -pm 0755 "$built" "$payload/bin/$binary"
    # The app's public surface ships at the payload root, as `tilolang package`
    # stages it: the launcher names that file to the app, which reads it from
    # there, and relays fetch it from the registry by the hash its ops name.
    surface="$repo_root/$(dirname "$manifest")/surface.json"
    if [[ -f $surface ]]; then
        install -pm 0644 "$surface" "$payload/surface.json"
    fi
    sed "s|^\(identity  *= *\)\"ed25519:[0-9a-fA-F]*\"|\1\"ed25519:$pubkey\"|" \
        "$repo_root/$manifest" > "$staged_manifest"
    python3 "$repo_root/tools/apps/dev_app_versions.py" --manifest "$staged_manifest" --version "$version"
    "$repo_root/os/scripts/stamp-runtime.sh" "$staged_manifest" "$runtime_id"
    python3 "$repo_root/tools/apps/app_package_isa.py" stage --arch "$native_arch" \
        --manifest "$staged_manifest" --binary "$payload/bin/$binary" --output "$staged_manifest"
    tapp="$out/tapp/$name-$version-$(uname -m).tapp"
    binary_bytes=$(stat -c %s "$built")
    printf 'packing app=%s binary=%s binary_bytes=%s output=%s\n' \
        "$name" "$built" "$binary_bytes" "$tapp"
    if "$release_dir/tilo-app-package" pack \
        --manifest "$staged_manifest" --payload "$payload" \
        --identity "$identity" --output "$tapp"; then
        :
    else
        pack_status=$?
        printf 'pack failed: app=%s output=%s exit_status=%s binary_bytes=%s limit=%s\n' \
            "$name" "$tapp" "$pack_status" "$binary_bytes" "$max_tapp_bytes" >&2
        exit "$pack_status"
    fi
    tapp_bytes=$(stat -c %s "$tapp")
    # What a client downloads: the compressed twin the registry publishes
    # beside the .tapp. Measured here, then dropped; publishing writes its own.
    twin="$out/work/$name.tapp.zst"
    "$release_dir/tilo-app-package" compress --output "$twin" "$tapp" >/dev/null
    zst_bytes=$(stat -c %s "$twin")
    rm -f "$twin"
    printf 'packed app=%s output=%s tapp_bytes=%s limit=%s zst_bytes=%s\n' \
        "$name" "$tapp" "$tapp_bytes" "$max_tapp_bytes" "$zst_bytes"
    "$release_dir/tilo-app-package" verify --trusted-key "$pubkey" "$tapp"
    (( tapp_bytes <= max_tapp_bytes )) || {
        over=$(( tapp_bytes - max_tapp_bytes ))
        printf '%s is %s bytes (limit %s); shared-runtime packaging regressed\n' \
            "$tapp" "$tapp_bytes" "$max_tapp_bytes" >&2
        printf 'app %s is over its size budget by %s bytes; it is not released this time\n' \
            "$name" "$over" >&2
        failed_apps+=("$name"$'\t'"over its size budget of $max_tapp_bytes bytes (+$over)")
        rm -f "$tapp"
    }
done < <(jq -r '.catalog[] | select(.kind == "native") | [.name,.package,.binary,.id,.version,.manifest] | @tsv' "$plan")

# --- tilolang packages --------------------------------------------------------
# A package's payload is its compiled module, and it runs on the tilolang runtime bundle: the
# bundle's one binary (crates/lang/tilolang-process) is built by the same thin graph, and the bundle
# is the `tilolang/<version>` each package names as its entrypoint runtime and lists under
# `optional-runtimes`, so a device installs the bundle along with the apps that need it.
if (( tilolang_apps > 0 )); then
    # shellcheck source=/dev/null
    . "$repo_root/tools/apps/tilolang_packages.sh"
    tilolang_version=$(tilolang_runtime_version "$repo_root" "$runtime_id")
    tilolang_bin="$thin_app_dir/tilolang-process"
    [[ -f $tilolang_bin ]] || { printf 'missing tilolang runtime binary: %s\n' "$tilolang_bin" >&2; exit 1; }
    tilolang_bundle="$out/runtime/tilolang/$tilolang_version"
    tilolang_bake_runtime "$release_dir/tilo-runtime-bundle" "$tilolang_bin" \
        "$release_dir/tilolang-std" "$repo_root" \
        "$runtime_identity" "$tilolang_bundle" "$tilolang_version" \
        || { printf 'baking the tilolang runtime bundle failed\n' >&2; exit 1; }
    # `tilolang build` keeps each tapp's own name (`<last id segment>.tapp`); the collection
    # names every tapp `<app>-<version>-<arch>`, native or not, so a client reads one scheme.
    # Every package the apps use is in the plan (a selection brings them along), and each is
    # signed beside them, so a library is installed with the apps that need it.
    tilolang_out="$out/work/tilolang"
    tilolang_arch=$(uname -m)
    mkdir -p "$tilolang_out"
    while IFS=$'\t' read -r name dir id version runtime; do
        printf 'building tilolang app=%s id=%s runtime=%s\n' "$name" "$id" "$runtime"
        # A package names the exact Tilo runtime build, as a native app does: a device offers a
        # Tilo OS version only when its runtime names the build, never a bare release.
        if tilolang_build_package "$release_dir/tilolang" "$repo_root" "$dir" "$name" \
            "$tilolang_out" "$identity" "$version" "$runtime_id" "$id"; then
            # Published without the modules of the apps it uses, which its manifest pins by hash
            # and an install fetches; those go beside it as payload objects, uploaded with it so
            # the registry reviews the package before it holds those builds.
            rm -rf "$out/objects/$name"
            "$release_dir/tilo-app-package" own --objects "$out/objects/$name" \
                --output "$out/tapp/$name-$version-$tilolang_arch.tapp" "$tilolang_out/$name.tapp"
            [[ -n $(ls -A "$out/objects/$name") ]] || rmdir "$out/objects/$name"
        else
            printf 'app %s does not compile; it is not released this time\n' "$name" >&2
            failed_apps+=("$name"$'\t'"its compile failed")
        fi
    done < <(jq -r '.tilolang[] | [.app,.dir,.id,.version,.runtime] | @tsv' "$plan")
fi

# The runtime itself, as the registry offers it: a `kind = "runtime"`
# package whose payload is the signed bundle above, split into its thin
# form plus content-addressed payload objects that are uploaded beside it.
runtime_package_version=0.1.0
if [[ -n ${TILO_APP_RELEASE_SOURCE:-} ]]; then
    runtime_package_version="0.1.${TILO_APP_RELEASE_SEQUENCE}+g${TILO_APP_RELEASE_SOURCE}"
fi
"$repo_root/tools/apps/pack-runtime-package.sh" \
    "$out/runtime/tilo-runtime/$runtime_version" so.tilo.runtime "Tilo runtime" \
    "$runtime_package_version" "$identity" "$release_dir" "$out/runtime-package" >/dev/null
# The tilolang runtime the tilolang apps execute, as the registry offers it beside them, in a
# directory of its own: a runtime package's directory holds its payload objects and nothing else.
if (( tilolang_apps > 0 )); then
    "$repo_root/tools/apps/pack-runtime-package.sh" \
        "$tilolang_bundle" so.tilo.runtime.tilolang "Tilolang runtime" \
        "$runtime_package_version" "$identity" "$release_dir" "$out/runtime-package/tilolang" >/dev/null
fi

# The language runtimes the selected apps name (`optional-runtimes =
# ["bun/1.4.5+bun"]`): a `kind = "runtime"` package of each, built from its
# pinned upstream release (tools/apps/runtime_packages.sh), beside the signed
# bundle it offers under runtime/<name>/<version>. A runtime the release
# already ships with the Tilo runtime has no package here.
mkdir -p "$out/runtime-package/language"
# The SDK's client a bun program imports is bundled into bun's runtime package
# (tools/apps/runtime_packages.sh), and it is written against the API `tilo sdk gen`
# writes: a release that ships bun writes both now, the way `sdk-gen` does.
if [[ " ${language_runtimes[*]} " == *" bun "* && -z ${TILO_SDK_TYPESCRIPT:-} ]]; then
    sdk_work=$(mktemp -d "${TMPDIR:-/tmp}/tilo-app-sdk.XXXXXX")
    mkdir -p "$sdk_work/sdk/typescript"
    tar -C "$repo_root/sdk/typescript" --exclude=node_modules -cf - . \
        | tar -C "$sdk_work/sdk/typescript" -xf -
    if ! TILO_SDK_GEN="$sdk_work/gen" bash "$repo_root/tools/ci/sdk-gen.sh" write "$sdk_work/gen" \
        || ! bash "$repo_root/tools/ci/sdk-gen.sh" place "$sdk_work/sdk" "$sdk_work/gen"; then
        printf 'the SDK the bun runtime package bundles was not written\n' >&2
        exit 1
    fi
    export TILO_SDK_TYPESCRIPT="$sdk_work/sdk/typescript"
fi
# shellcheck source=/dev/null
. "$repo_root/tools/apps/runtime_packages.sh"
for runtime in "${language_runtimes[@]}"; do
    case "$runtime" in
        tilo-runtime | tilolang) continue ;;
        bun | python) ;;
        *)
            printf 'no package build for the runtime `%s` the app set names\n' "$runtime" >&2
            exit 1
            ;;
    esac
    runtime_package_build "$runtime" "$release_dir/tilo-runtime-bundle" "$release_dir" \
        "$identity" "$out" "$runtime_package_version" >/dev/null
done

# Every language other than English, as the registry offers it: one signed
# `kind = "language-pack"` package per locale, data for every architecture
# (either build signs the same bytes), beside its registry listing. A size
# check, which packages one app, leaves them out.
if [[ -z ${TILO_APP_SKIP_LANGUAGE_PACKS:-} ]]; then
    python3 "$repo_root/tools/apps/language_packs.py" pack "$repo_root" "$out/language-packs" \
        "$runtime_package_version" "$identity" "$pubkey" "$release_dir/tilo-app-package" >/dev/null
fi

# Apps that did not make it (a compile that failed, a tapp over its budget) stay on their last
# good release: the plan names only the apps this release has, and the publication reads this
# list to say which ones it left and why.
if (( ${#failed_apps[@]} > 0 )); then
    printf '%s\n' "${failed_apps[@]}" > "$out/failed-apps"
    drop_failed_apps "$out/failed-apps"
fi

# The index names the key the apps are signed with: a system that installs the collection lists
# it as its own app publisher, whose apps alone may ask for the system's settings.
python3 - "$plan" "$out/tapp" "$out/index.json" "$(uname -m)" "${GITHUB_SHA:-unknown}" "$runtime_id" \
    "$pubkey" <<'PY'
import hashlib, json, pathlib, sys
plan = json.load(open(sys.argv[1], encoding="utf-8"))
directory = pathlib.Path(sys.argv[2])
entries = []
for app in plan["catalog"]:
    path = next(directory.glob(f"{app['name']}-{app['version']}-*.tapp"))
    entries.append({**app, "runtime": sys.argv[6], "file": path.name,
                    "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
json.dump({"format": 1, "architecture": sys.argv[4], "source": sys.argv[5],
           "app_publisher": sys.argv[7].lower(), "apps": entries},
          open(sys.argv[3], "w", encoding="utf-8"), indent=2, sort_keys=True)
PY
(cd "$out" && find tapp runtime runtime-package/language -type f -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS \
    && sha256sum index.json >> SHA256SUMS)
tar --sort=name --mtime="@$source_epoch" --owner=0 --group=0 --numeric-owner \
    -C "$out" -czf "$out/tilo-apps-$(uname -m).tar.gz" tapp runtime runtime-package/language index.json SHA256SUMS
(
  cd "$out"
  sha256sum "tilo-apps-$(uname -m).tar.gz" > "tilo-apps-$(uname -m).tar.gz.sha256"
)
printf 'packaged %s app(s) in %s\n' "$(jq '.apps | length' "$out/index.json")" "$out"
