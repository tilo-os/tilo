#!/usr/bin/env bash
# A retry of the server install proof (os/dev/test-server-plan-install-cycle.sh) from a base,
# rebuilding only the components this tree changed.
#
#   server-plan-retry.sh layers OUT             what to rebuild, and its layers (server-plan-retry-layers)
#   server-plan-retry.sh fetch OUT              the base, unpacked (server-plan-base-fetch)
#   server-plan-retry.sh proof LAYERS BASE RETAINED OUT
#                                               the proof run on BASE with LAYERS,
#                                               its retained Fedora from RETAINED
#                                               (server-plan-install-retry)
#
# The base is what publish-server-plan-base built from one commit of main and pushed as one
# image: the installer medium's bundle with a development server image as its target, the test
# Imager that names that bundle, and the owner's dev disk. tools/ci/server-plan-base.env names
# its commit and the image by digest, so the base moves only when someone dispatches it again
# and commits that file, never with main; the retry reads it from the tree under test.
#
# The machine the proof boots comes prepared from server-plan-retained: the pinned Fedora
# Cloud Base image with cloud-init done, its root grown and the staging tools installed. The
# proof backs its per-cycle overlay with that image and adds the cycle's SSH key through a
# small NoCloud seed on its boot, so no run repeats the first boot or a dnf install.
#
# What differs from that commit (tools/ci/server-plan-retry.py select) is built as tilo-vm
# layers, the ones `tilo-vm swap` installs (os/components.toml), with the compiler cache and
# without link-time optimisation, and each side of the proof takes its own:
#
#   server  the installed server image's programs. The live installer copies their layers into
#           the installed server's tilo-vm state, and its first boot merges them before its
#           services start.
#   medium  the programs the live medium itself runs. The Imager stages their layers apart
#           (/etc/tilo/medium-layers), and a development medium applies them to its own root
#           before its installer starts (os/dev/tilo-medium-layers.service). Only a medium that
#           trusts development signatures is built with that unit; a release medium is sealed
#           and never has it.
#   owner   the OS image's programs, which the owner's dev disk takes through its own steps
#           before its session starts.
#
# A change the base would have to be rebuilt for (a boot component such as the kernel or the
# installer medium's own UI, a program of the encrypted root's early boot, the layer mechanism
# itself, the OS images' own files) stops the retry before anything boots, and says which and
# why. A medium-set change needs a base whose Imager stages the medium's layers: one published
# from a tree that has this path. An older base's Imager refuses the request, naming the
# argument, so publish a new base once after landing it. What the retry carries but cannot
# fully reach (the initramfs copy of the sign-in program) is printed as a note and does not
# stop it.
#
# OUT/timings.tsv records every step's seconds; the log ends with them as a table.
set -euo pipefail
forge=https://code.tilo.so/tilo/tilo.git
die() { printf 'server plan retry: %s\n' "$*" >&2; exit 1; }
note() { printf 'server plan retry: %s\n' "$*" >&2; }
repo=$(cd "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
mode=${1:?usage: server-plan-retry.sh layers OUT | fetch OUT | proof LAYERS BASE RETAINED OUT}
case $mode in
  layers | fetch) out=${2:?} ;;
  proof) built=${2:?} fetched=${3:?} retained=${4:?} out=${5:?} ;;
  *) die "unknown mode $mode" ;;
esac

rm -rf "$out"
mkdir -p "$out"
timings=$out/timings.tsv
: > "$timings"
step_name="" step_started=$SECONDS
step() {
  [[ -z $step_name ]] || printf '%s\t%s\n' "$step_name" "$((SECONDS - step_started))" >> "$timings"
  step_name=$1 step_started=$SECONDS
  [[ -z $step_name ]] || note "step: $step_name"
}
table() {
  step ""
  printf '\n%-28s %8s\n' step seconds
  awk -F'\t' '{ printf "%-28s %8s\n", $1, $2; total += $2 } END { printf "%-28s %8s\n", "total", total }' "$timings"
}
trap table EXIT

base=$repo/tools/ci/server-plan-base.env
read_base() {
  [[ -s $base ]] || die "no base: dispatch publish-server-plan-base on main (t dispatch --repo tilo --ref main@green publish-server-plan-base --publish) and commit the COMMIT= and IMAGE= lines its log ends with as ${base#"$repo"/}"
  base_commit=$(sed -n 's/^COMMIT=//p' "$base") base_image=$(sed -n 's/^IMAGE=//p' "$base")
  [[ $base_commit =~ ^[0-9a-f]{40}$ ]] || die "${base#"$repo"/} names no commit"
  [[ $base_image =~ ^registry\.tilo\.so/[a-z0-9/_-]+@sha256:[0-9a-f]{64}$ ]] \
    || die "${base#"$repo"/} names no image by digest"
  printf 'base: %s (%s)\n' "$base_commit" "$base_image"
}

if [[ $mode == layers ]]; then
  step base
  read_base
  git -C "$repo" cat-file -e "$base_commit^{commit}" 2>/dev/null \
    || git -C "$repo" fetch -q --depth=1 --no-tags "$forge" "$base_commit" \
    || die "the base commit $base_commit is not on the forge"
  step select
  select_args=(--base "$base_commit")
  [[ ${TILO_SERVER_PLAN_ALLOW_BASE_DRIFT:-${T_INPUT_ALLOW_BASE_DRIFT:-0}} != 1 ]] || select_args+=(--allow-base-drift)
  python3 "$repo/tools/ci/server-plan-retry.py" select "${select_args[@]}" > "$out/selection.json"
  components=$(jq -r '.components | join(" ")' "$out/selection.json")
  printf 'components: %s\n' "${components:-none}"
  printf 'into the installed server: %s\n' "$(jq -r '.server | join(" ")' "$out/selection.json")"
  printf 'into the live medium: %s\n' "$(jq -r '.medium | join(" ")' "$out/selection.json")"
  printf 'into the owner device: %s\n' "$(jq -r '.owner | join(" ")' "$out/selection.json")"
  printf 'from the tree as they are: %s\n' "$(jq -r '.direct | join(" ")' "$out/selection.json")"
  if jq -e '.base_drift | length > 0' "$out/selection.json" >/dev/null; then
    note "WARNING: TILO_SERVER_PLAN_ALLOW_BASE_DRIFT=1 — these components stay at the base commit:"
    jq -r '.base_drift[] | "  \(.path // .component)\(if .programs then " (" + (.programs | join(", ")) + ")" else "" end): \(.reason)"' \
      "$out/selection.json" >&2
  fi
  jq -r '.notes[] | "  note: \(.component)\(if .programs then " (" + (.programs | join(", ")) + ")" else "" end): \(.reason)"' \
    "$out/selection.json" >&2
  if jq -e '.refused | length > 0' "$out/selection.json" >/dev/null; then
    jq -r '.refused[] | "  \(.path // .component)\(if .programs then " (" + (.programs | join(", ")) + ")" else "" end): \(.reason)"' \
      "$out/selection.json" >&2
    die "this change needs a new base, which this retry would not test: land it, then dispatch publish-server-plan-base from the newest green commit of main (--ref main@green) (or set TILO_SERVER_PLAN_ALLOW_BASE_DRIFT=1 to swap only the layerable components against the existing base)"
  fi
  step build
  layers=$out/layers
  mkdir -p "$layers"
  # Pre-build all plain release-profile components (no extra/dev features) in one unified
  # cargo invocation so Cargo resolves features once and compiles crates in parallel instead
  # of running 10+ sequential `cargo build --release` invocations. Pack those layers with
  # `--no-build` BEFORE building any component with extra/dev features (such as
  # `native-runtime-host` with `tilo-daemon/dev-overrides`, which shares the `tilo-runtime`
  # binary name with `host-server`).
  manifest_json=$(python3 "$repo/os/scripts/install-components.py" --list --format json)
  batch_components=()
  other_components=()
  for component in $components; do
    if jq -e --arg c "$component" '
      .[] | select(.name == $c)
      | .profile == "release"
        and (.packages | length > 0)
        and (.features | length == 0)
        and (.dev_features | length == 0)
    ' <<<"$manifest_json" >/dev/null; then
      batch_components+=("$component")
    else
      other_components+=("$component")
    fi
  done
  if (( ${#batch_components[@]} >= 2 )); then
    mapfile -t batch_args < <(jq -r --argjson names "$(printf '%s\n' "${batch_components[@]}" | jq -R . | jq -s .)" '
      [ .[] | select(.name as $n | $names | index($n)) ] as $sel
      | (($sel | map(.packages[]) | unique | map("-p", .))
         + ($sel | map(.bins[]) | unique | map("--bin", .)))[]
    ' <<<"$manifest_json")
    note "unified release build for ${#batch_components[@]} components: ${batch_components[*]}"
    (cd "$repo" && CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-off}" \
      CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}" \
      CARGO_PROFILE_RELEASE_DEBUG="${CARGO_PROFILE_RELEASE_DEBUG:-0}" \
      cargo build --locked --profile release "${batch_args[@]}")
    if printf '%s\n' "${batch_args[@]}" | grep -qx 'pam-tilo'; then
      (cd "$repo" && CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-off}" \
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}" \
        CARGO_PROFILE_RELEASE_DEBUG="${CARGO_PROFILE_RELEASE_DEBUG:-0}" \
        cargo build --locked --profile release -p pam-tilo --lib)
    fi
    # Compute dirty_tree_hash once for all parallel layer packs instead of running
    # `git status` + `git diff HEAD` 14 times concurrently on the read-only source tree.
    dirty_status=$(git -C "$repo" status --porcelain 2>/dev/null || true)
    dirty_diff=$(git -C "$repo" diff HEAD 2>/dev/null || true)
    dirty_hash=$(printf '%s\n%s' "$dirty_status" "$dirty_diff" | sha256sum | awk '{print $1}')
    # Pack all pre-built release layers in parallel; each writes its own `<component>.{tar,json}`.
    pack_pids=()
    for component in "${batch_components[@]}"; do
      TILO_VM_DIRTY_TREE_HASH="$dirty_hash" bash "$repo/tools/ci/server-plan-layer.sh" "$component" "$layers" --no-build &
      pack_pids+=($!)
    done
    pack_failed=0
    for pid in "${pack_pids[@]}"; do
      wait "$pid" || pack_failed=1
    done
    (( pack_failed == 0 )) || exit 1
  else
    for component in "${batch_components[@]}"; do
      bash "$repo/tools/ci/server-plan-layer.sh" "$component" "$layers"
    done
  fi
  for component in "${other_components[@]}"; do
    # tilo-vm's own packer: the same build and layout `tilo-vm swap --builder remote` makes.
    bash "$repo/tools/ci/server-plan-layer.sh" "$component" "$layers"
  done
  exit 0
fi

if [[ $mode == fetch ]]; then
  # Outside the proof's VM, whose user-mode network moves a few MB/s; kept by t under the base
  # file's key, so retries on one base fetch it once.
  step base
  read_base
  step fetch
  python3 "$repo/tools/ci/publish/server-plan-base.py" fetch "$base_image" "$out/base" > "$out/base-config.json"
  [[ $(jq -r .commit "$out/base-config.json") == "$base_commit" ]] \
    || die "the base image was built from $(jq -r .commit "$out/base-config.json"), not $base_commit"
  du -sh --apparent-size "$out/base"
  exit 0
fi

step base
read_base
[[ $(jq -r .base "$built/selection.json") == "$base_commit" ]] \
  || die "the layers were selected against $(jq -r .base "$built/selection.json"), not the base $base_commit"
[[ $(jq -r .commit "$fetched/base-config.json") == "$base_commit" ]] \
  || die "the fetched base is of $(jq -r .commit "$fetched/base-config.json"), not $base_commit"
base_dir=$fetched/base
printf 'components swapped: %s\n' "$(jq -r '.components | join(" ")' "$built/selection.json")"

step proof
layers=$built/layers
selection=$built/selection.json
server_layers=$out/server-layers medium_layers=$out/medium-layers owner_layers=$out/owner-layers
mkdir -p "$server_layers" "$medium_layers" "$owner_layers"
for component in $(jq -r '.server[]' "$selection"); do cp "$layers/$component".* "$server_layers/"; done
for component in $(jq -r '.medium[]' "$selection"); do cp "$layers/$component".* "$medium_layers/"; done
for component in $(jq -r '.owner[]' "$selection"); do cp "$layers/$component".* "$owner_layers/"; done
args=(--bundle-dir "$base_dir" --imager "$base_dir/imager" --owner-disk "$base_dir/owner-disk.qcow2"
      --retained-image "$retained" --release-tag imager-v0.0.0 --out "$out/proof")
[[ -z $(ls -A "$server_layers") ]] || args+=(--development-layers "$server_layers")
[[ -z $(ls -A "$medium_layers") ]] || args+=(--medium-layers "$medium_layers")
[[ -z $(ls -A "$owner_layers") ]] || args+=(--owner-layers "$owner_layers")
proof_steps() {
  # The proof's own stages, as the seconds since the one before (its evidence/steps.jsonl).
  local steps=$out/proof/evidence/steps.jsonl
  [[ -s $steps ]] || return 0
  printf '\nproof stages (seconds since the stage before, from the proof start):\n'
  jq -rs --argjson start "$proof_started" \
    'reduce .[] as $s ({last: $start, rows: []}; {last: $s.at, rows: (.rows + ["\($s.step)\t\($s.at - .last)"])}) | .rows[]' \
    "$steps" | awk -F'\t' '{ printf "  %-26s %8s\n", $1, $2 }'
}
proof_started=$(date +%s)
trap 'proof_steps; table' EXIT
bash "$repo/os/dev/test-server-plan-install-cycle.sh" "${args[@]}"
