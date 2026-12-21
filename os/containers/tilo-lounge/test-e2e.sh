#!/usr/bin/env bash
# The web page and the tilo.sh stack end to end, on one stack: the Lounge's
# server, the API server, the web entry and the programs this checkout built,
# brought up once by tilo-sh/stack.sh as production's manifests bring them up
# (their images' entrypoints, their environment, production's Caddy in front).
# The site every flow meets is the web entry image's, not a server beside it,
# and the API is the API server. They start once; then every flow runs at the
# same time against them, each as people of its own (a fresh browser profile
# per person, so a fresh root, device and membership). The invitation-only
# flows start their own servers. Each flow has its own time limit.
#
# Each flow drives a headless Chromium of its own, not a context of one
# shared browser: every page here draws through WebGPU in software, and a
# browser has one GPU process, so pages sharing a browser wait on each other's
# frames (measured: frames handed to the GPU drawn 21-39 s later, app opens of
# 28-46 s, a page stuck starting its graphics), and the clipboard a setup
# copies its prompt to is the browser's own, which two flows' setups would
# overwrite.
#
#   signin         a fresh startup identity approves on the site a server key
#                  `tilo do account/keys#create` asks for (tilo-sh/check.sh's step 1); the
#                  visa run reads the key it made
#   directory      the Lounge lists itself in its public directory as the
#                  deployment named it, with its entry and default role, and
#                  every record it read on start read whole
#   boot           the page arrives, joins and opens Notes with no exception
#                  or panic (integration/page-boot.mjs)
#   agent-setup    a person sets Tilo up through their agent (this commit's
#                  `tilo`), comes back on a reload and signs in again on a
#                  fresh browser
#   setup-resume   a setup lands where it was through reloads, closed tabs,
#                  history, a second tab, a code running out and the network
#                  dropping
#   visa           the visa run against the API server (check.sh's steps 2-6):
#                  applicant workspaces, a one-workspace key and MCP, the agent
#                  fills the form, a reviewer joins by invitation and takes the
#                  run back, and the revoked keys are refused
#   entry          fresh visitors' entry into the Lounge, timed (check.sh's
#                  step 7)
#   passkey        a visitor keeps themselves with a passkey and signs in with
#                  it again (check.sh's step 7b)
#   wait-list      a stranger at an invitation-only entry is kept on its wait
#                  list and confirms through the mail (a second Lounge, whose
#                  entry takes people by invitation: the one policy the stack
#                  cannot have at once)
#   onboarding     one stranger's whole way in, on a whole tilo.sh of its own
#                  (test-onboarding.sh: the stack, whose entry takes people by
#                  invitation as production's does): the wait list and its
#                  confirmation mail, the invitation the person who runs the
#                  host sends from the workspace's own wait list and the mail it
#                  carries, the workspace they land in and the agent set up
#                  there; the passkey that brings them back on a browser that
#                  forgot the site, into a workspace of their own; a second
#                  workspace they make; and a visitor with no invitation, still
#                  refused (integration/onboarding.mjs)
#
# usage: test-e2e.sh BUNDLE WORK [FLOW…]
# BUNDLE is the web entry bundle the wait list's Lounge serves
# (tools/ci/publish/web-entry-bundle.sh); the stack's site is
# TILO_SH_SITE's. WORK keeps what each flow found under WORK/<flow>/ and its
# output in WORK/<flow>.log, and the stack's logs in WORK/state/logs. FLOW names
# the flows to run (default: all; E2E_FLOWS, space separated, too); `visa`
# brings `signin` with it. Needs node,
# chromium, curl, bwrap, the stack's environment (TILO_SH_PROGRAMS,
# TILO_SH_LOUNGE, TILO_SH_SITE, TILO_SH_CADDY naming what t built), and
# TILO_SERVER_BIN, TILO_CRYPTO_BIN, TILO_FONTS_DIR and TILO_CLI_BIN for the wait
# list's Lounge and the setups. E2E_FLOW_SECONDS bounds each flow (default: 40
# steps).
set -euo pipefail
usage='usage: test-e2e.sh BUNDLE WORK [FLOW…]'
lounge_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$lounge_dir/../../.." && pwd)
integration=$lounge_dir/integration
tilo_sh=$repo/os/containers/tilo-sh

# One flow, as the run below starts each: in a session of its own under its
# limit, with what the stack is in the environment (E2E_*), so a flow that
# hangs is stopped with everything it started.
if [[ ${1:-} == --flow ]]; then
  flow=$2 out=$E2E_WORK/$2
  case $flow in
    wait-list)
      # A second Lounge, whose entry takes people by invitation: the one
      # deployment setting the stack above cannot have at once, on addresses
      # of its own (direct-lounge.sh, LOUNGE_PORT_BASE).
      exec bash "$lounge_dir/test-wait-list.sh" "$E2E_BUNDLE" "$out" ;;
    onboarding)
      # A whole tilo.sh of its own, on addresses of its own: the stack's entry
      # takes people by invitation, so it cannot be the one above.
      ONBOARDING_PORT_BASE=25100 exec bash "$lounge_dir/test-onboarding.sh" "$E2E_BUNDLE" "$out" ;;
  esac
  site_origin=$E2E_SITE server_origin=$E2E_SERVER workspace=$E2E_WORKSPACE stack=$E2E_STACK
  case $flow in
    directory)
      page=$(curl -fsS --max-time 5 -X POST "$server_origin/peer/v1/directory") \
        || { echo 'FAIL: the directory did not answer'; exit 1; }
      printf '%s\n' "$page" > "$out/listing.json"
      E2E_PAGE=$page python3 -c '
import json, os, sys
workspace = sys.argv[1]
page = json.loads(os.environ["E2E_PAGE"])
listings = page.get("workspaces")
if listings is None or len(listings) != 1:
    sys.exit(f"FAIL: the directory lists {listings and len(listings)} workspaces, not the Lounge alone: {page}")
listing = listings[0]
expected = {
    "name": "Lounge",
    "description": "The Tilo community: chat, notes and a shared desktop",
    # A role preset on the wire, which a site capitalises where it shows one.
    "defaultRole": "editor",
    "entry": f"directory/{workspace}/",
    "workspace": workspace,
}
wrong = {field: listing.get(field) for field, want in expected.items() if listing.get(field) != want}
if wrong:
    sys.exit(f"FAIL: the listing differs from the deployment'"'"'s: {wrong} (wanted {expected})")
print("ok: the directory lists the Lounge, joined at its entry as an editor")
' "$workspace"
      exit ;;
    boot) exec node "$integration/page-boot.mjs" "$site_origin" "$server_origin" "$out" ;;
    agent-setup|setup-resume)
      exec node "$integration/$flow.mjs" "$site_origin" "$server_origin" "$TILO_CLI_BIN" "$out" ;;
    signin|visa|entry|passkey) exec bash "$tilo_sh/check.sh" --flow "$flow" ;;
  esac
  exit 2
fi
bundle=${1:?$usage}
work=${2:?$usage}
shift 2
all=(signin directory boot agent-setup setup-resume visa entry passkey wait-list onboarding)
asked=("$@")
[[ ${#asked[@]} -gt 0 ]] || read -r -a asked <<< "${E2E_FLOWS:-${all[*]}}"
for flow in "${asked[@]}"; do
  [[ " ${all[*]} " == *" $flow "* ]] \
    || { echo "no flow $flow; the flows are: ${all[*]}" >&2; exit 2; }
done
wants() { [[ " ${asked[*]} " == *" $1 "* ]]; }
# The visa run reads the key the startup approved.
if wants visa && ! wants signin; then asked+=(signin); fi
tilo_bin=${TILO_CLI_BIN:-}
[[ -x $tilo_bin ]] || { echo 'TILO_CLI_BIN names no tilo command (the setups and the startup run it)' >&2; exit 2; }
# How this run paces itself, for a node that draws every page's WebGPU in
# software beside a full node's other jobs (t's): a step of the page drivers
# is 20 s there, not the 5 s a machine with a GPU needs (answers measured 10-50
# s, a window reaching another person's strip 122 s, a search opening 45 s and
# more), each flow has 480 s, and E2E_PARALLEL run at once. A step that hangs
# still fails within its few steps and names itself; each is set by its
# variable.
export TILO_STEP_SECONDS=${TILO_STEP_SECONDS:-20}
# A flow's bound is its steps, as every wait in it is: 40 of them is 800 s at a
# software-drawn node's 20 s step and three minutes' work on a machine with a
# GPU. A flow that hangs is still stopped, and named, at its end.
limit=${E2E_FLOW_SECONDS:-$((40 * TILO_STEP_SECONDS))}

rm -rf "$work"
mkdir -p "$work"
for flow in "${asked[@]}"; do
  mkdir -p "$work/$flow"
done
began=$SECONDS
phase_at=$SECONDS
timing() { printf 'TIMING %s seconds=%s total=%s\n' "$1" "$((SECONDS - phase_at))" "$((SECONDS - began))"; phase_at=$SECONDS; }

# Only the open-entry flows share a deployment. The invitation-only flows
# start their own servers, even when selected on their own.
export E2E_WORK=$work E2E_BUNDLE=$bundle
shared=false
for flow in "${asked[@]}"; do
  case $flow in
    wait-list|onboarding) ;;
    *) shared=true ;;
  esac
done
if $shared; then
  # A daemon profile needs local filesystem permissions. In a VM the output
  # directory is a shared mount. Keep only the logs there.
  scratch_state=
  if [[ -z ${TILO_SH_STATE:-} ]]; then
    scratch_state=$(mktemp -d)
    export TILO_SH_STATE=$scratch_state
  fi
  # The pages here are people arriving at the Lounge's own page, so the
  # deployment opens none of its apps in front of it.
  export TILO_SH_HOME_APP=
  # The stack runs no VM host here: what a workspace's own VM adds is
  # tilo-sh-local-vm's, on a node with KVM.
  export TILO_SH_VM_HOST=${TILO_SH_VM_HOST:-0}
  # The site's /releases: the command the flows run, packed as a release packs
  # it, so the stack serves a release without this check waiting on the
  # release's own statically linked build (cli-x86_64's).
  if [[ -z ${TILO_SH_CLI_DIR:-} ]]; then
    export TILO_SH_CLI_DIR=$work/release
    mkdir -p "$TILO_SH_CLI_DIR"
    bash "$repo/tools/ci/publish/cli-release.sh" pack "$tilo_bin" "$TILO_SH_CLI_DIR/tilo-linux-x86_64.tar.gz"
  fi
  export TILO_SH_TILO_BIN=$tilo_bin
  finish_shared_stack() {
    bash "$tilo_sh/stack.sh" down || true
    if [[ -n $scratch_state ]]; then
      mkdir -p "$work/state"
      cp -r "$scratch_state/logs" "$work/state/" || true
      rm -rf -- "$scratch_state"
    fi
  }
  trap finish_shared_stack EXIT
  # Its flows' people arrive as strangers and enter the Lounge as guests: the
  # entry open to anyone, not production's, which takes people by invitation.
  # The wait-list and onboarding flows set their own.
  export TILO_SH_ADMISSION=${TILO_SH_ADMISSION:-open}
  bash "$tilo_sh/stack.sh" up --fresh
  # Sourced after it is up, for its addresses and its helpers (find_tilo,
  # sdk_python): the site, the server and the entry every flow meets, and the one
  # tilo command they run.
  # shellcheck source=../tilo-sh/stack.sh
  . "$tilo_sh/stack.sh"
  workspace=$(cat "$state/server/lounge/workspace-id")
  log=$state/logs/server.log
  bash "$tilo_sh/stack.sh" status || true
  timing 'phase=the stack up'

  # Every device a flow starts (the `tilo` command's, and the daemon beside it)
  # is given the apps a device image carries: the store it reads them from, the
  # runtimes they execute, and the key they and the packages are trusted by. A
  # page of the person's own workspace is served by it, so it needs what a
  # computer has — nothing here is special to any app. The layer is the one the
  # Lounge's context carries, which the stack's server was started on.
  device=$work/device
  mkdir -p "$device/data" "$device/bin"
  install -m 0755 "$lounge/bin/app" "$device/bin/app"
  TILO_INSTALL=$device/bin/app TILO_RUNTIME_BUNDLE_DIR=$lounge/runtimes \
    sh "$lounge_dir/install-apps.sh" "$lounge/packages" "$device/apps" \
    || { echo "FAIL: could not install the apps a flow's device runs" >&2; exit 1; }
  # The CLI uses TILO_APPS_DATA_DIR below. Bundles live in the store it names.
  ln -sfn "$lounge/runtimes" "$device/apps/runtimes"
  # A daemon names its data directory itself, from its runtime profile
  # (`crates/core/tilo-runtime/src/profile.rs`): this account's daemon keeps its profile
  # under its home and reads the device store under that profile.
  daemon_profile=$HOME/.local/state/tilo/runtime
  mkdir -p -m 0700 "$daemon_profile/data" "$daemon_profile/data/tilo-apps"
  ln -sfn "$lounge/runtimes" "$daemon_profile/data/tilo-apps/runtimes"

  # The host's own listener, which a page dials over WebTransport and pins by its
  # certificate (tools/web/chrome.mjs): the browsers the flows open are pinned to the
  # certificate this stack serves there, and to no other.
  export TILO_WEB_PIN_CERTIFICATES="https://127.0.0.1:$server_web_port"

  export E2E_SITE=$site_origin E2E_SERVER=$server_origin E2E_WORKSPACE=$workspace \
    E2E_STACK=$tilo_sh/stack.sh E2E_API_URL=$api_origin TILO_CLI_BIN=$tilo_bin \
    TILO_APPS_DATA_DIR=$device/apps XDG_DATA_HOME=$device/data \
    TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE=$lounge/runtime-publishers.txt
fi

# What each of the stack's services complained about while it ran: each error
# and warning it logged, without its time, with how often. A failing check
# keeps none of its outputs, so where a service stopped answering is said
# here, beside the flows that waited for it.
service_complaints() {
  local name file said
  for name in server api web tls; do
    file=$state/logs/$name.log
    [[ -s $file ]] || continue
    said=$(sed -E 's/\x1b\[[0-9;]*m//g' "$file" | grep -E '^[0-9T:.-]+Z +(ERROR|WARN) ' \
      | sed -E 's/^[0-9T:.-]+Z +//' | sort | uniq -c | sort -rn | head -20 || true)
    [[ -z $said ]] || { echo "--- $name complained (count, level, where, what):"; echo "$said"; }
  done
}

# Every record a start reads, read whole: a sealed write left out of its
# history, a record it cannot open, or a seeded app that did not settle serves
# people an empty or unloadable app.
verify_records_read() {
  local broken
  broken=$(grep -E 'writes of its history that do not merge|invalid automerge input|duplicate seq|does not open: |open the chat.s channels|seed(ing)? .* failed' "$log" || true)
  [[ -z $broken ]] || {
    echo 'FAIL: a record did not read whole:' >&2
    head -20 <<< "$broken" >&2
    service_complaints >&2
    exit 1
  }
  echo 'ok: every record the Lounge read on start read whole'
}

# run_flow FLOW: FLOW in a session of its own, bounded by its limit.
declare -A flow_started=() flow_of=()
running=()
run_flow() {
  flow_started[$1]=$(date +%s)
  setsid timeout -k 5 "$limit" bash "$0" --flow "$1" > "$work/$1.log" 2>&1 &
  flow_of[$!]=$1
  running+=("$!")
}
# await_flow: the next flow to end, in the order they end, so each one's
# seconds are its own; its result, and on failure what it said.
failed=()
# The machine as a flow ends: load against cores, the CPU pressure (the share
# of the last ten seconds something runnable waited for a core) of the machine
# and of this job, and the memory this job has used of what it is given with
# how many of its processes the kernel killed for it — a page whose renderer
# died under a full run reads differently from one the product crashed on a
# machine with room.
machine_now() {
  local load pressure job used limit oom
  load=$(cut -d' ' -f1 /proc/loadavg 2>/dev/null)
  pressure=$(sed -n 's/^some avg10=\([0-9.]*\).*/\1/p' /proc/pressure/cpu 2>/dev/null)
  job=$(sed -n 's/^some avg10=\([0-9.]*\).*/\1/p' /sys/fs/cgroup/cpu.pressure 2>/dev/null)
  used=$(sed -n 's/^anon \([0-9]*\).*/\1/p' /sys/fs/cgroup/memory.stat 2>/dev/null)
  limit=$(cat /sys/fs/cgroup/memory.max 2>/dev/null)
  oom=$(sed -n 's/^oom_kill \([0-9]*\).*/\1/p' /sys/fs/cgroup/memory.events 2>/dev/null)
  printf 'load %s on %s cores, this job given %s threads, cpu pressure %s%% (machine) %s%%, memory %s of %s used with %s killed (this job)' \
    "${load:-?}" "$(nproc --all)" "${OMP_NUM_THREADS:-?}" "${pressure:-?}" "${job:-?}" \
    "$(gib "${used:-0}")" "$(gib "${limit:-0}")" "${oom:-?}"
}
# BYTES as GiB, to one place; a limit of `max` is no limit at all.
gib() {
  [[ $1 == max || ! $1 =~ ^[0-9]+$ ]] && { printf 'no limit'; return; }
  awk -v bytes="$1" 'BEGIN { printf "%.1f GiB", bytes / 1073741824 }'
}
await_flow() {
  local status=0 pid= left=() one
  wait -n -p pid "${running[@]}" || status=$?
  for one in "${running[@]}"; do [[ $one == "$pid" ]] || left+=("$one"); done
  running=("${left[@]}")
  set -- "${flow_of[$pid]}"
  # Whatever the flow left running goes with it.
  kill -KILL -- "-$pid" 2>/dev/null || true
  # Its own seconds: from its start to its log's last word, not to when this
  # run got round to it.
  local took=$(($(stat -c %Y "$work/$1.log") - ${flow_started[$1]}))
  ((status != 124)) || echo "FAIL: $1 did not finish in ${limit}s" >> "$work/$1.log"
  if ((status == 0)); then
    printf 'TIMING flow=%s seconds=%s result=ok (%s)\n' "$1" "$took" "$(machine_now)"
    grep -E '^(TIMING|ok:)' "$work/$1.log" | sed "s/^/  [$1] /" || true
  else
    printf 'TIMING flow=%s seconds=%s result=FAIL (%s)\n' "$1" "$took" "$(machine_now)"
    # A failed check keeps no outputs: where the flow got to, step by step,
    # and what it said last are said here.
    echo "--- $1's steps:"
    grep -E '^(TIMING|ok:)' "$work/$1.log" | sed "s/^/  [$1] /" || true
    # Why, as the flow said it: a page's console after it can push the
    # reason itself out of the last lines.
    echo "--- $1 failed on:"
    grep -E '^FAIL' "$work/$1.log" | sed "s/^/  [$1] /" || true
    # The pages' connection warnings (a closed transport, said once a track)
    # are left out: dozens of them pushed the flow's own account of the page
    # out of these lines.
    echo "--- $1 said (its last 80 lines but connection warnings):"
    grep -v 'moq_net::' "$work/$1.log" | tail -80 | sed "s/^/  [$1] /" || true
    failed+=("$1")
  fi
}

if $shared; then verify_records_read; fi

# The startup identity first, in its own flow: the visa run reads the key its
# page approved.
if wants signin; then
  run_flow signin
  await_flow
fi

parallel=()
for flow in "${asked[@]}"; do [[ $flow == signin ]] || parallel+=("$flow"); done
# The visa run has nothing to run without the key the startup approved.
if [[ " ${parallel[*]} " == *' visa '* && " ${failed[*]} " == *' signin '* ]]; then
  echo 'TIMING flow=visa seconds=0 result=FAIL (the startup approved no key)'
  failed+=(visa)
  kept=()
  for flow in "${parallel[@]}"; do [[ $flow == visa ]] || kept+=("$flow"); done
  parallel=("${kept[@]}")
fi
# At most E2E_PARALLEL flows at once (default 4), the longest first, the next
# starting as one ends. Every page here draws in software, and a node gives a
# run so many cores: past that, more pages at once make every step of every
# flow slower rather than the run shorter (measured: with nine flows and four
# people cases at once, steps a run of three cases passes in 15-20 s ran out at
# 45 s - a search opening, a composer showing, a call's channel).
order=(setup-resume visa boot wait-list onboarding agent-setup entry passkey directory)
queue=()
for flow in "${order[@]}"; do [[ " ${parallel[*]} " == *" $flow "* ]] && queue+=("$flow"); done
at_once=${E2E_PARALLEL:-4}
for flow in "${queue[@]}"; do
  ((${#running[@]} < at_once)) || await_flow
  run_flow "$flow"
done
while ((${#running[@]})); do await_flow; done
timing "phase=every flow side by side (${parallel[*]})"

# What the services complained about while the flows ran, on every run,
# passing or not.
if $shared; then service_complaints; fi
printf 'TIMING phase=end seconds=%s total=%s\n' 0 "$((SECONDS - began))"
if ((${#failed[@]})); then
  echo "FAIL: ${failed[*]}"
  exit 1
fi
echo "ok: every flow passed (${asked[*]}) in $((SECONDS - began))s"
