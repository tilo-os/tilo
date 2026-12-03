#!/usr/bin/env bash
# The OS image's acceptance scenarios in tilo-vm, run in a micro-VM on an
# x86-64 node with KVM. The disk is this
# tree's own dev image as os-dev-disk-x86_64 installed it (os/dev/build-image.sh,
# the disk the dev channel publishes); each run boots a throwaway overlay of it.
# tilo-vm is tilo-vm-binary-x86_64's. scripts/vm-acceptance/run.py then drives
# the checks.
#
#   vm-acceptance.sh           what vm-acceptance runs
#   vm-acceptance.sh cohort    what vm-acceptance-cohort runs: the launcher,
#                              install, tilo-session and apps+runtime layers vm-cohort.sh
#                              produced from this commit enter through verified
#                              swap-artifact, verified by the tilo-vm it built
#                              from main
#   vm-acceptance.sh e2e-agents
#                              what e2e-agents runs: the coding agents'
#                              end-to-end scenario (checks/agents_e2e.py) on
#                              this tree's own disk, nothing swapped, its
#                              report in /target/e2e-agents/report
#   vm-acceptance.sh e2e-ws-branch
#                              what e2e-ws-branch runs: a workspace set up
#                              once and branched (checks/ws_branch_e2e.py),
#                              on this tree's own disk, nothing swapped, its
#                              report written on this guest's disk and
#                              copied to /target/e2e-ws-branch/report at the
#                              end; `--input hold=SECONDS` keeps a failed
#                              run's VM up, listed for `t vm console`
#
# Inputs (t dispatch <check> --input name=value; every other run gets the
# defaults):
#   swap     vm-acceptance only: none, all (every userspace component in
#            os/components.toml), or a comma-separated list (components,
#            app:<dir>) to build from this tree and swap in, which exercises
#            the swap path; the image is this tree's already
#   only     comma-separated check ids or areas; empty: every check, or on a
#            working tree the checks its changes select (or, from `t test
#            --test`, the ones T_TEST_FILTER names)
#   outputs  the slot's outputs
#   gl       virgl: auto, on or off
#   budgets  report (the default on t) or check: whether a measurement over its
#            budget (frame times, idle CPU, memory, boot and open times) fails
#            its check or is reported as over-budget. t's shared workers run
#            the VM without a GPU beside other jobs, so their timings say more
#            about the worker than the commit: budgets check again once the
#            suite runs on dedicated or GPU runners.
#
# vm-acceptance runs the suite in shards (run.py SHARDS), and
# writes the selection it ran beside them, in /target/vm-acceptance/only, for
# vm-acceptance-perf. Each shard t gives this job in T_SHARDS (all of them when it gives none) in a
# VM of its own, with its report and performance records in
# /target/vm-acceptance/<shard>/report, and a `t-shard: <shard> passed|failed`
# line for t. vm-acceptance-cohort runs the whole suite in one VM, so its swaps
# are imported once, into /target/vm-acceptance/report.
set -euo pipefail

mode=${1:-}
[[ -z $mode || $mode == cohort || $mode == e2e-agents || $mode == e2e-ws-branch ]] \
  || { echo "usage: vm-acceptance.sh [cohort|e2e-agents|e2e-ws-branch]" >&2; exit 2; }
arch=x86_64
work=/var/tmp/vm-acceptance
reports=${CARGO_TARGET_DIR:-/target}/vm-acceptance
[[ $mode != e2e-agents ]] || reports=${CARGO_TARGET_DIR:-/target}/e2e-agents
# The workspace-branch scenario writes its report on this guest's own disk and copies it into
# the outputs when it ends: a descriptor held open on the outputs' virtio-fs share for a long
# run can start failing with EBADF partway (tools/ci/publish/os-dev-disk.sh).
published=""
if [[ $mode == e2e-ws-branch ]]; then
  published=${CARGO_TARGET_DIR:-/target}/e2e-ws-branch
  reports=$work/e2e-ws-branch
fi
check=/target/publish/os-dev-disk/$arch/disk
tilo_vm=/target/tilo-vm-bin/tilo-vm
cohort=/target/vm-cohort
verifier=/target/vm-cohort-verifier
run_user=acceptance
# Where the time goes, phase by phase, for the log.
phase() { echo "vm-acceptance: $1 at ${SECONDS}s"; }

# The guest's userspace is the builder image with the check's setup layer over it
# (tools/ci/packages/vm-acceptance.txt); without that layer the packages come from
# dnf. The disk is installed already and tilo-vm built, so nothing here images a
# disk or compiles.
bash tools/ci/install-packages.sh tools/ci/packages/vm-acceptance.txt
command -v virsh qemu-system-x86_64 qemu-img passt ssh sudo >/dev/null
python3 -c 'import PIL'
phase 'tools ready'

./os/dev/assert-native-arch.sh "$arch"
python3 os/dev/probe-kvm.py "$arch" || {
  echo 'this node cannot create a KVM VM; the acceptance suite never runs under TCG' >&2
  exit 1
}

rm -rf "$work" "$reports" ${published:+"$published"}
mkdir -p "$work" "$reports" ${published:+"$published"}

# A run without a git checkout names its commit.
target=${TILO_ACCEPTANCE_COMMIT:-$(git rev-parse HEAD)}
disk=$check/disk.qcow2
[[ -s $disk && -s $check/image-digest ]] \
  || { echo "no installed dev disk in $check: the check needs os-dev-disk-$arch" >&2; exit 1; }
[[ -x $tilo_vm ]] || { echo "no $tilo_vm: the check needs tilo-vm-binary-$arch" >&2; exit 1; }
# t gives this run the disk its own tree's inputs built (the need), whatever commit first
# built it: the disk names its image by digest, the commit is this run's.
commit=$target
oci_digest=$(cat "$check/image-digest")

swap=${T_INPUT_SWAP:-none}
case $swap in
  none) swap="" ;;
  all)
    swap=$(python3 -c '
import tomllib
print(",".join(c["name"] for c in tomllib.load(open("os/components.toml", "rb"))["component"]
               if c.get("kind") == "userspace"))') ;;
esac
artifact_args=()
if [[ $mode == cohort ]]; then
  # The cohort's identity comes from its producer's outputs, the receipt digest
  # included: t hands a check only the outputs of the result it needs.
  handoff=$cohort/handoff.json
  [[ -s $handoff && -x $verifier/tilo-vm-artifact ]] \
    || { echo "no cohort: vm-acceptance-cohort needs vm-cohort-$arch and vm-cohort-verifier-$arch" >&2; exit 1; }
  field() { jq -er ".$1" "$handoff"; }
  [[ $(field source) == "$target" ]] || { echo "the cohort is of $(field source), this tree is $target" >&2; exit 1; }
  swap=$(field components)
  install -m 0755 "$verifier/tilo-vm-artifact" /usr/local/bin/tilo-vm-artifact
  cp -a "$cohort/cohort" "$work/cohort"
  artifact_args=(--artifact-receipt "$work/cohort/manifest.json" --artifact-source "$target"
                 --artifact-builder-image "$(field builder_image)" --artifact-run-id "$(field run_id)"
                 --artifact-run-attempt "$(field run_attempt)" --artifact-receipt-sha256 "$(field receipt_sha256)"
                 --artifact-tilo-vm /usr/local/bin/tilo-vm-artifact)
  echo "cohort of ${target:0:12} verified by tilo-vm of main $(jq -r .commit "$verifier/verifier.json")"
fi

# A run of someone's tree checks what its changes reach; main checks all. `t test
# vm-acceptance --test 'A15|W16'` names the checks itself (T_TEST_FILTER: check ids or
# areas, `|`-separated); each shard then boots only if it holds one of them.
only=${T_INPUT_ONLY:-}
if [[ $mode == e2e-agents ]]; then
  # The scenario's checks, all of them: each sets up what it needs through the ones before it.
  only=agents-e2e
  swap=""
elif [[ $mode == e2e-ws-branch ]]; then
  only=ws-branch-e2e
  swap=""
  # The slot session starts with the launcher keeping each app's own output and with its branches
  # and launches logged in full, in the session log the check reads when a step fails.
  export TILO_ACCEPTANCE_SESSION_ENV="TILO_LAUNCHER_DEBUG_STDERR=1 RUST_LOG=info,tilo_session::workspace_branch=debug,tilo_session::apps=debug"
  # `--test hold` keeps a failed run's VM up for an hour, to reach it with `t vm list`, then
  # `t vm console`: a shell in the box.
  # `--test hold`, or `t dispatch e2e-ws-branch --input hold=SECONDS`, keeps a failed run's VM up
  # for a shell in it.
  [[ ${T_TEST_FILTER:-} != *hold* ]] || export TILO_ACCEPTANCE_HOLD_S=3600
  [[ ${T_INPUT_HOLD:-0} == 0 ]] || export TILO_ACCEPTANCE_HOLD_S=$T_INPUT_HOLD
  if (( ${TILO_ACCEPTANCE_HOLD_S:-0} > 0 )); then
    bash tools/ci/hold-vm.sh "e2e-ws-branch: the box, held" $((TILO_ACCEPTANCE_HOLD_S + 5400)) &
  fi
elif [[ -n ${T_TEST_FILTER:-} ]]; then
  only=${T_TEST_FILTER//|/,}
elif [[ -z $only && -z ${T_TRIGGER:-} ]]; then
  mapfile -t paths < <({ git diff --name-only "$(git merge-base main HEAD)" HEAD; git diff --name-only HEAD; } | sort -u)
  (( ${#paths[@]} == 0 )) || only=$(python3 scripts/vm-acceptance/ci_select.py "${paths[@]}")
fi
# The checks this run selected, for vm-acceptance-perf: it compares the groups the
# records come from, so a dispatch of --only A14 owes only A14's measurements.
printf '%s\n' "$only" > "$reports/only"

gl=${T_INPUT_GL:-auto}
case $gl in
  auto) compgen -G '/dev/dri/renderD*' >/dev/null && gl=on || gl=off ;;
  on|off) ;;
  *) echo 'gl must be auto, on or off' >&2; exit 1 ;;
esac
outputs=${T_INPUT_OUTPUTS:-1920x1080@1,1280x800@1.25}
budgets=${T_INPUT_BUDGETS:-report}
[[ $budgets == report || $budgets == check ]] || { echo 'budgets must be report or check' >&2; exit 1; }
echo "testing ${target:0:12} on its own dev image $oci_digest; swap: ${swap:-nothing}; checks: ${only:-all}; gl=$gl; budgets: $budgets"

export TILO_TEST_ASSET_CACHE=${TILO_TEST_ASSET_CACHE:-$work/test-assets}
bash tools/ci/vm-host-programs.sh

# The swaps build as the session user, in a copy of the tree it owns, with the
# builder's toolchain (rust-toolchain.toml's) and a download cache of its own.
src=$PWD
if [[ -n $swap ]]; then
  src=$work/src
  cp -a --reflink=auto "$PWD" "$src"
  export CARGO_HOME=$work/cargo-home
  mkdir -p "$CARGO_HOME"
fi
# tilo-vm keeps its run receipts under the tree's target/dev-runs.
mkdir -p "$src/target/dev-runs"

# The installed disk stays as it is, never booted: the run's disk is a qcow2
# overlay of it that the session user owns, with the provenance record beside it,
# and tilo-vm boots a throwaway overlay of that, so R06 still times a cold boot.
base=$disk
disk="$work/tilo-dev-${commit:0:9}.qcow2"
qemu-img create -q -f qcow2 -F qcow2 -b "$base" "$disk"
jq -n --arg commit "$commit" --arg subject "$(git log -1 --format=%s "$commit" 2>/dev/null)" \
  --arg time "$(git log -1 --format=%cI "$commit" 2>/dev/null)" --arg digest "$oci_digest" \
  --arg built "$(date -u +%Y-%m-%dT%H:%M:%S+00:00)" --arg source "t os-dev-disk-$arch" \
  '{commit:$commit, subject:$subject, commit_time:$time, oci_digest:$digest,
    built_at:$built, built_by:"t vm-acceptance", source:$source}' > "$disk.provenance.json"

# libvirt's session daemon runs as an unprivileged user, as on a workstation.
id "$run_user" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$run_user"
uid=$(id -u "$run_user")
install -d -m 0700 -o "$run_user" -g "$run_user" "/run/user/$uid"
[[ -w /dev/kvm && -r /dev/kvm ]] && [[ $(stat -c %a /dev/kvm) == 666 ]] || chmod 0666 /dev/kvm
# install -d gives -o only to the directories it names, so .config is named too: a
# root-owned .config would leave the user unable to make tilo-vm's config and keys there.
install -d -o "$run_user" -g "$run_user" "/home/$run_user/.config" "/home/$run_user/.config/libvirt"
# The micro-VM's /dev has no /dev/stdin to install from.
printf 'max_core = 0\n' > "/home/$run_user/.config/libvirt/qemu.conf"
chown "$run_user:" "/home/$run_user/.config/libvirt/qemu.conf"
chown -R "$run_user:" "$work" "$reports" "$src/target"
# The person's own session on this host, where adding a box as their device is confirmed
# (tools/ci/vm-host-person.sh): what each `tilo-vm vm start` answers its asking card through.
export TILO_HOST_CONTROL=/run/user/$uid/tilo-host-control.sock
keep=$(env | sed -n 's/^\(RUSTC_WRAPPER\|SCCACHE_[A-Z0-9_]*\|CARGO_[A-Z0-9_]*\|RUSTUP_HOME\|TILO_[A-Z0-9_]*\)=.*/\1/p' \
  | grep -vx CARGO_TARGET_DIR | paste -sd, -)
as_user() { sudo -n -u "$run_user" -H --preserve-env="$keep" env "XDG_RUNTIME_DIR=/run/user/$uid" "PATH=$PATH" "$@"; }
# Read whole before matching: `grep -q` stops at the first match and, under pipefail, the
# SIGPIPE virsh then gets ended a run with status 141 and nothing said.
caps=$(as_user virsh --connect qemu:///session capabilities)
grep -q "<domain type='kvm'" <<<"$caps" || { echo "libvirt's session daemon offers no KVM domain" >&2; exit 1; }
as_user bash tools/ci/vm-host-person.sh "$work/tilo-runtime.log"

args=(--disk "$disk" --commit "$commit" --outputs "$outputs" --budgets "$budgets"
      --tilo-vm /usr/local/bin/tilo-vm --runner t)
[[ -z $swap ]] || args+=(--swap "$swap" --swap-from "$src" --swap-ref "$target")
args+=("${artifact_args[@]}")
[[ -z $only ]] || args+=(--only "$only")
[[ $gl != on ]] || args+=(--gl)
phase 'VM host ready'
cd "$src"

# One part of the suite (a shard, or all of it) in a VM of its own, its report printed.
part() {
  local report=$1
  shift
  local status=0
  as_user mkdir -p "$report"
  as_user env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0='*' \
    python3 scripts/vm-acceptance/run.py "${args[@]}" --out "$report" \
    --records "$report/records.jsonl" "$@" || status=$?
  [[ ! -f $report/report.md ]] || cat "$report/report.md"
  # A failed check keeps no outputs, so its text evidence (tracebacks, boot check,
  # memory maps, shell runtime excerpts) is printed here, bounded by report.py.
  if [[ -s $report/failure-evidence.txt ]]; then
    echo "## Evidence of the failed checks"
    cat "$report/failure-evidence.txt"
  fi
  [[ ! -f $report/report.json ]] || jq -r '"score: \([.results[] | select(.status == "pass")] | length)/\(.results | length) checks pass (\(.overall))"' "$report/report.json"
  return "$status"
}

status=0
if [[ $mode == e2e-agents ]]; then
  part "$reports/report" --locales en || status=$?
  phase 'scenario done'
  exit "$status"
fi
if [[ $mode == e2e-ws-branch ]]; then
  part "$reports/report" --locales en || status=$?
  phase 'scenario done'
  cp -a "$reports/report" "$published/report"
  exit "$status"
fi
if [[ $mode == cohort ]]; then
  part "$reports/report" || status=$?
  phase 'scenarios done'
  exit "$status"
fi
shards=${T_SHARDS:-$(python3 -c '
import importlib.util
spec = importlib.util.spec_from_file_location("run", "scripts/vm-acceptance/run.py")
run = importlib.util.module_from_spec(spec)
spec.loader.exec_module(run)
print(" ".join(run.SHARDS))')}
unreached=""
for shard in $shards; do
  if [[ -n $unreached ]]; then
    # The same disk and tilo-vm in a fresh VM fail the same way: say so, rather than wait
    # out the same bounds once per shard.
    echo "not run: shard $unreached could not reach a working session on this disk (its P00 above)"
    echo "t-shard: $shard failed"
    continue
  fi
  if part "$reports/$shard/report" --shard "$shard"; then
    phase "shard $shard passed"
    echo "t-shard: $shard passed"
  else
    status=1
    phase "shard $shard failed"
    echo "t-shard: $shard failed"
    if jq -e '[.results[].id] == ["P00"]' "$reports/$shard/report/report.json" >/dev/null 2>&1; then
      unreached=$shard
    fi
  fi
done
exit "$status"
