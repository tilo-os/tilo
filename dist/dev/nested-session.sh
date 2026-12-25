#!/usr/bin/env bash
# Run a nested Tilo desktop in a window on the current (non-Tilo) desktop, with
# Tilo's own apps installed as signed packages, so the launcher lists them and
# runs them the way it does on Tilo OS: sandboxed, with resources, actions,
# collaboration and the action broker. The model gateway runs beside it, so the
# workspace agent can plan once a provider is configured in Settings, and so
# does the ush supervisor (as its user unit starts it), with an env-runtime in
# the session's system store, so Terminal opens a shell.
#
# Nothing is installed system-wide and nothing needs root. Everything lives in
# one state directory: a scratch HOME and XDG tree, the app store, the runtime
# bundle, a development publisher key and a development identity. The compositor
# gets a private XDG_RUNTIME_DIR and D-Bus session, so its sockets, services
# and portals cannot collide with the host desktop or another Tilo session.
#
# Usage:
#   dist/dev/nested-session.sh [options] [-- extra session arguments]
#
# Options:
#   --apps "NAME ..."  apps to install (directory names under apps/; "files"
#                      means file-explorer, and a tilolang package is a
#                      directory under apps/tl, or any package by its path,
#                      absolute or from the checkout's root, such as
#                      examples/rust-tally): the set nested-session-build.sh
#                      builds (the default) or a subset of it, possibly none.
#   --install-tapp FILE  also install this signed package (repeatable): a
#                      tilolang app `tilolang run` built for this session.
#   --app-publisher KEY  also list this Ed25519 public key (hex) as the system's
#                      own app publisher (repeatable): the key another
#                      session's state signed the packages handed in with
#                      --install-tapp with. The state's own key is always listed.
#   --state DIR        state directory (default: $XDG_STATE_HOME/tilo-nested)
#   --no-build         use the last build in target/nested-session (or in
#                      $TILO_NESTED_SESSION_BUILD, where a check hands its
#                      build over in a read-only tree)
#   --prepare-only     build, install and exit; --reset-identity is ignored
#   --reset-identity   discard the development person with their workspaces and
#                      found a new one: the new person's workspace starts fresh.
#                      Apps already installed in this state stay installed; --apps
#                      adds to them. A build that fails after the reset leaves
#                      the state reset: the next start founds a new person.
#   --fresh-desktop    forget workspaces and open windows; keep identity and apps
#   --headless         run without a window on the offscreen backend, for
#                      scripted runs driven only through tilo-control. Its
#                      device relays through nothing, probes no gateway and
#                      finds no device on any network, as an offline one; a
#                      caller that needs it reachable elsewhere names
#                      TILO_RELAY or TILO_LAN_NETWORKS.
#   --software         render with Mesa's software Vulkan driver (lavapipe)
#                      only, and never open this machine's GPU: the session
#                      and every app it launches load lavapipe alone, and
#                      the session advertises no render node, so it neither
#                      probes the GPU's drivers nor exchanges a buffer with
#                      it. For agents and tests beside a live desktop.
#   --community SITE   the community site this session is in (a site's
#                      address, as /etc/tilo/community.toml names one): it
#                      joins the site's home workspace through the site's entry
#                      as a computer joins tilo.sh's Lounge. Without it
#                      the session follows this machine's configuration.
#   --ready FILE       once the session answers on its control socket, write the
#                      socket, the runtime directory, the state directory and the
#                      device store to FILE as JSON (also kept as session.json in
#                      the runtime directory)
#   --until-stdin-closes  end when stdin reaches its end: a tool that starts the
#                      session on a pipe whose write end only it holds ends it
#                      however the tool ends, a kill included
#   --print-runtime    print the private runtime directory a session on
#                      --state uses, and exit: a tool that has to reach into a
#                      session (its mounts, its sockets) asks here instead of
#                      deriving the path a second time
#
# The window opens at 1280x800 logical pixels; set TILO_WINIT_SIZE=WxH
# (logical pixels) to choose another size. A headless session renders a
# 1280x800 output; set TILO_HEADLESS_SIZE=WxH to choose another size, and
# TILO_HEADLESS_SCALE=S (or TILO_HEADLESS_PANEL_MM=WxH, the panel's physical
# size, from which the scale is derived) to have it draw at that density —
# the same the DRM backend takes from its connector, so a HiDPI panel's
# desktop can be driven and photographed headless. TILO_HEADLESS_OUTPUTS
# names further displays, space-separated as the session's `--output` takes
# them (`NAME=WxH[@X,Y][:SCALE]`), each at its own scale where it names one.
#
# dist/dev/nested-session-build.sh builds everything with cargo, into
# target/nested-session. Re-running repackages only apps
# whose binary, manifest or surface changed. A changed shared runtime
# repackages every app, since apps link its exact build.
set -euo pipefail
export LC_NUMERIC=C

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
# A runtime directory a device's daemon answers in is the machine's, and this session leaves it.
# shellcheck source=dist/dev/session-runtime.sh
. "$repo_root/dist/dev/session-runtime.sh"
built_apps=$("$repo_root/dist/dev/nested-session-build.sh" --apps)
apps=$built_apps
state=${XDG_STATE_HOME:-$HOME/.local/state}/tilo-nested
build=1
prepare_only=0
reset_identity=0
fresh_desktop=0
headless=0
software=0
print_runtime=0
until_stdin_closes=0
community=
install_tapps=()
app_publishers=()
ready_out=
session_args=()

die() { printf 'nested-session: %s\n' "$*" >&2; exit 1; }
# What this script says carries the time since it started: a start a person waits out says
# where the wait went, in the one log it is read from.
began=${EPOCHREALTIME/[.,]/}
say() {
    local now=${EPOCHREALTIME/[.,]/} ms
    ms=$(( (now - began) / 1000 ))
    printf '[%3d.%03ds] ==> %s\n' $(( ms / 1000 )) $(( ms % 1000 )) "$*" >&2
}

while (($#)); do
    case $1 in
        --apps) apps=${2?--apps needs a list}; shift 2 ;;
        --install-tapp) install_tapps+=("$(realpath -m "${2:?--install-tapp needs a file}")"); shift 2 ;;
        --app-publisher) app_publishers+=("${2:?--app-publisher needs a key}"); shift 2 ;;
        --ready) ready_out=$(realpath -m "${2:?--ready needs a file}"); shift 2 ;;
        --state) state=${2:?--state needs a directory}; shift 2 ;;
        --no-build) build=0; shift ;;
        --prepare-only) prepare_only=1; shift ;;
        --reset-identity) reset_identity=1; shift ;;
        --fresh-desktop) fresh_desktop=1; shift ;;
        --headless) headless=1; shift ;;
        --software) software=1; shift ;;
        --print-runtime) print_runtime=1; shift ;;
        --until-stdin-closes) until_stdin_closes=1; shift ;;
        --community) community=${2:?--community needs a site}; shift 2 ;;
        -h|--help) sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p}' "$0"; exit 0 ;;
        --) shift; session_args=("$@"); break ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
done

# The tool that started this script stops it by closing stdin, also while it is still building
# and installing: the whole process group then ends, the build's jobs with it (bash runs no trap
# while it waits on a command in front of it, so ending this shell alone would leave them). Once
# the session starts, the lifeline below takes over and ends it through its cleanup.
early_lifeline=
if ((until_stdin_closes)); then
    exec 3<&0
    { cat <&3 >/dev/null; kill -TERM -- "-$$" 2>/dev/null || kill -TERM "$$"; } &
    early_lifeline=$!
    exec 3<&-
fi

# A headless session reaches this machine and nothing else: no relay, no number 0 DNS, no gateway
# port mapping, and no local discovery on any network. The first setting is the one every endpoint
# of a device reads (`TILO_RELAY`, settings_store::relay); the second is the one discovery reads
# (`TILO_LAN_NETWORKS`, tilo_endpoint_reachability). A person running one with a window relays as
# their device does, and a caller that needs a headless session reachable elsewhere names the relay
# or the networks it reaches through.
if ((headless)); then
    [[ -n ${TILO_RELAY:-} ]] || export TILO_RELAY=none
    [[ -n ${TILO_LAN_NETWORKS:-} ]] || export TILO_LAN_NETWORKS=none
fi

host_runtime=${XDG_RUNTIME_DIR:-}
host_display=
# --print-runtime and --prepare-only start nothing, so they ask for no display.
if ((!headless && !print_runtime && !prepare_only)); then
    [[ -n $host_runtime ]] || die "XDG_RUNTIME_DIR is unset"
    [[ -n ${WAYLAND_DISPLAY:-} ]] || die "run this from a Wayland desktop session (WAYLAND_DISPLAY is unset), or pass --headless"
    case $WAYLAND_DISPLAY in
        /*) host_display=$WAYLAND_DISPLAY ;;
        *) host_display=$host_runtime/$WAYLAND_DISPLAY ;;
    esac
    [[ -S $host_display ]] || die "host Wayland socket $host_display does not exist"
    # A Tilo desktop admits a Wayland client that it did not launch only
    # when the client shares its user and mount namespaces: anything else
    # could be a sandboxed app reaching past its launch. A toolbox or other
    # container is such a namespace, and the host compositor drops the
    # connection ("Connection reset by peer"). The session needs no
    # toolchain, so it runs on the host itself.
    # A check that runs its own host desktop inside the same container says so
    # (TILO_NESTED_HOST_IN_CONTAINER=1): that desktop shares its namespaces.
    if [[ -e /run/.containerenv || -e /.dockerenv ]] && [[ ${TILO_NESTED_HOST_IN_CONTAINER:-} != 1 ]]; then
        die "run the windowed session on the host, not inside a container (toolbox): the host desktop refuses Wayland clients from other namespaces; --headless works anywhere"
    fi
fi

state=$(realpath -m "$state")
[[ $state != / ]] || die "refusing state directory $state"
# A state directory this session keeps its own XDG tree in is not the caller's: a start removes
# fonts, bin and system below it. Refuse the caller's configuration, data, state or cache, a
# parent of one, or a Tilo tree containing it.
for base in ${HOME:+"$HOME/.config" "$HOME/.local/share" "$HOME/.local/state" "$HOME/.cache"} \
            "${XDG_CONFIG_HOME:-}" "${XDG_DATA_HOME:-}" "${XDG_STATE_HOME:-}" "${XDG_CACHE_HOME:-}"; do
    [[ -n $base ]] || continue
    base=$(realpath -m "$base")
    # A caller naming the trees the session re-exports (a CI seat does) is the session's own.
    case $base in
        "$state"/config|"$state"/data|"$state"/state|"$state"/cache) continue ;;
        "$state"/home/.config|"$state"/home/.local/share|"$state"/home/.local/state|"$state"/home/.cache) continue ;;
    esac
    [[ $base != "$state" && $base != "$state"/* ]] \
        || die "refusing state directory $state: it holds the caller's $base"
    [[ $state != "$base/tilo" && $state != "$base/tilo"/* ]] \
        || die "refusing state directory $state: it is inside the person's own $base/tilo"
done
# The compositor's own runtime directory: private sockets, services and the
# control socket, under a login runtime directory so it stays on tmpfs and
# per-user. Never under the state directory: a unix socket's path holds 108
# bytes, and a state directory sits as deep as its caller's output directory
# (a worktree's own target/session-e2e is already too deep for it). A login
# session's own XDG_RUNTIME_DIR comes first; a container's exec leaves it
# unset even though the user's /run/user/<uid> is there, so that comes next,
# and a directory this user owns in /tmp last.
runtime_base=$host_runtime
own_runtime_base=0
if [[ -z $runtime_base ]]; then
    seat=/run/user/$(id -u)
    if [[ -d $seat && -w $seat ]]; then
        runtime_base=$seat
    else
        # A directory of this user's own in /tmp: the shortest place that exists
        # without a login seat, and the same one on every run, so a tool that
        # asks for it (--print-runtime) finds the session.
        runtime_base=/tmp/tilo-runtime-$(id -u)
        own_runtime_base=1
    fi
    say "no XDG_RUNTIME_DIR: the session's runtime directory is under $runtime_base"
fi
# A session that is its machine's own login uses the seat's runtime directory
# itself (`TILO_SESSION_RUNTIME`), as a login does: the launcher's system grant
# and the compositor both name `/run/user/<uid>`, and Settings reads what they
# publish there. Any other session gets a private directory under the base, so
# two sessions beside one desktop never meet.
exact_runtime=0
if [[ -n ${TILO_SESSION_RUNTIME:-} ]]; then
    runtime=$(realpath -m "$TILO_SESSION_RUNTIME")
    runtime_base=$(dirname "$runtime")
    exact_runtime=1
else
    runtime=$runtime_base/tilo-nested-$(printf '%s' "$state" | sha256sum | cut -c1-12)
fi
# A session's own runtime directory is made afresh; a seat's is emptied, never
# removed: its parent (/run/user) is not this user's to write, and a login's
# directory outlives each session in it. A directory a device's daemon answers in
# is neither: the daemon serves the session from it, and clearing it would take
# away the socket the session reaches it at.
empty_runtime() {
    ((exact_runtime)) || return 0
    local entry
    for entry in "$runtime"/* "$runtime"/.[!.]*; do
        [[ -e $entry || -L $entry ]] || continue
        # A further device's runtime beside this one belongs to that device: its daemon answers
        # in it, and it stays for the session that device runs next.
        if [[ -d $entry ]] && machine_daemon_answers_in "$entry"; then
            continue
        fi
        rm -rf -- "$entry" 2>/dev/null || true
    done
}
# Where the session's sockets go is a pure answer, so asking it takes no
# tools, no build, no display and no state: a tool that reaches into a session
# asks here and gets the same path the session itself will use.
((print_runtime)) && { printf '%s\n' "$runtime"; exit 0; }

# Nothing from here on reaches the desktop this runs beside: not its session
# bus, its accessibility bus, its user manager, logind or the system bus. An
# earlier dev script that did stopped the host's graphical session. Every
# program below (the build's helpers, the gateway, ush, pipewire, the session
# and the apps it launches) inherits addresses that lead nowhere, and the
# session gets a bus of its own (session-bus.sh). The window is the one thing
# shared with the host desktop, through its Wayland socket alone.
# `cargo desktop --check` (tools/tilo-local) proves it.
for name in DBUS_STARTER_ADDRESS DBUS_STARTER_BUS_TYPE AT_SPI_BUS_ADDRESS \
            NOTIFY_SOCKET LISTEN_PID LISTEN_FDS LISTEN_FDNAMES MANAGERPID \
            XDG_SESSION_ID XDG_SESSION_TYPE XDG_SESSION_CLASS XDG_SESSION_DESKTOP \
            XDG_CURRENT_DESKTOP XDG_SEAT XDG_VTNR XDG_ACTIVATION_TOKEN DESKTOP_STARTUP_ID \
            PULSE_SERVER PIPEWIRE_REMOTE PIPEWIRE_RUNTIME_DIR GNOME_KEYRING_CONTROL; do
    unset "$name"
done
export DBUS_SESSION_BUS_ADDRESS=unix:path=$runtime/no-host-session-bus
# A session that serves its own machine (`TILO_SESSION_SYSTEM_BUS=1`, which a
# check's machine has and a desktop's guest does not) runs a system bus of its
# own, started below: never the desktop's the session may be running beside.
serve_system_bus=0
if [[ ${TILO_SESSION_SYSTEM_BUS:-} == 1 || ${TILO_MACHINE:-} == owned ]]; then
    serve_system_bus=1
    export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$runtime/dbus/system_bus_socket
else
    export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$runtime/no-system-bus
fi

# A live session is checked before anything is discarded.
pidfile=$state/session.pid
if [[ -f $pidfile ]] && kill -0 "$(<"$pidfile")" 2>/dev/null; then
    die "a nested session for $state is already running (pid $(<"$pidfile"))"
fi

# `--reset-identity` discards the development person and founds a new one before the build;
# `--prepare-only` ignores it, and a build that then fails leaves the reset done.
if ((reset_identity)) && ((!prepare_only)); then
    [[ $state != /var/lib/tilo && $state != /var/lib/tilo/* && /var/lib/tilo != "$state"/* ]] \
        || die "refusing state directory $state: it is the machine's own person store"
    if [[ ${TILO_SESSION_MACHINE_DAEMON:-} == 1 || ${TILO_SESSION_MACHINE_FILES:-} == 1 ]]; then
        die "--reset-identity cannot start a new person here: the machine serves this computer's \
device daemon or Files, and the person is in /var/lib/tilo. Run the session as its own device, \
with TILO_SESSION_MACHINE_DAEMON and TILO_SESSION_MACHINE_FILES unset."
    fi
    say "discarding the development identity and its workspaces"
    # shellcheck source=dist/dev/session-reset.sh
    . "$repo_root/dist/dev/session-reset.sh"
    discard_person_in "$state"
elif ((!prepare_only)) && compgen -G "$state/identity/device/certs/*.bin" >/dev/null; then
    say "keeping the identity already in $state/identity"
fi

mkdir -p "$state"
chmod 700 "$state"

# An app name is a directory under apps/ (a thin app this build carries) or
# under apps/tl (a tilolang package, built into its signed package below from
# the runtime the session bakes, as `--install-tapp` installs one). A name with a
# slash is a tilolang package's path, absolute or from the checkout's root: an
# example or an author's own package, built the same way.
tl_dir() {
    case $1 in
        /*) printf '%s\n' "$1" ;;
        */*) printf '%s\n' "$repo_root/$1" ;;
        *) printf '%s\n' "$repo_root/apps/tl/$1" ;;
    esac
}
# The packages handed in with --install-tapp, before the tilolang apps' own join them below.
handed_tapps=${#install_tapps[@]}
selected=()
tl_apps=()
for app in $apps; do
    if [[ $app != */* && -f $repo_root/apps/$app/tilo-app.toml ]]; then
        [[ " $built_apps " == *" $app "* ]] \
            || die "$app is not built for the nested session; add it to dist/dev/nested-session-build.sh"
        selected+=("$app")
    elif [[ -f $(tl_dir "$app")/app.tl ]]; then
        tl_apps+=("$app")
    else
        die "no app named $app under apps/ or apps/tl/, and no tilolang package at $app"
    fi
done

for tool in jq bwrap readelf python3 sha256sum; do
    command -v "$tool" >/dev/null || die "$tool is required on PATH"
done

# --- 1. Build -------------------------------------------------------------------
# One build (nested-session-build.sh) makes the host programs, the thin apps
# and the runtime library they link; its output lands in target/nested-session.
build_out=${TILO_NESTED_SESSION_BUILD:-$repo_root/target/nested-session}
bin=$build_out/bin
# A build shared read-only between sessions (TILO_NESTED_SESSION_BUILD) runs from this
# session's own directory of its programs: each is linked where it is, and the session writes
# beside the links what it keeps there (its fonts), which is why it needs a directory of its
# own. A check hands the build over on another filesystem and as its own account's: a hard link
# cannot span it, and copying every program costs seconds of a person's session start. A fresh
# tree has no build yet: the build below makes one.
if [[ -d $bin && ! -w $bin ]]; then
    rm -rf "$state/bin"
    mkdir -p "$state/bin"
    for program in "$bin"/*; do
        ln -s "$program" "$state/bin/$(basename "$program")"
    done
    say "this session's programs are linked from $bin"
    bin=$state/bin
fi
thin=$build_out/thin-app
if ((build)); then
    say "building the nested session (dist/dev/nested-session-build.sh)"
    "$repo_root/dist/dev/nested-session-build.sh" "$build_out" \
        || die "the nested-session build failed (see above)"
fi
# A build another tree made — shared through TILO_NESTED_SESSION_BUILD, left in a copied
# target/, or made before a source change — is refused by name: running it would run that
# tree's code as this one's (dist/dev/build-provenance.sh, and the session that read another
# tree's build as this tree's fixes failing).
#
# A check on t is handed its build by a need (TILO_NESTED_SESSION_ON_T, which its t.toml sets),
# whose key says which tree made it, so the build records none (nested-session-build.sh) and
# the tree is not hashed again here.
#
# A build of main's kept builds (`.tilo-build-provenance.main`) is not this tree's and says so:
# nested-session-build.sh took the pieces from the commits of main each check passed at, so the
# session starts in seconds instead of compiling main's newest head alone. It is said plainly,
# and `swap NAME` builds one from this tree; the check for this tree's code applies to the rest.
if [[ -z ${TILO_NESTED_SESSION_ON_T:-} ]]; then
    if [[ -s $build_out/.tilo-build-provenance.main ]]; then
        say "the session's programs are kept builds, not all of this tree's:"
        sed 's/^/      /' "$build_out/.tilo-build-provenance.main" >&2
        say "  swap NAME builds one from this tree"
    else
        "$repo_root/dist/dev/build-provenance.sh" verify "$build_out" "$thin"
    fi
fi
for name in tilo-session tilo-runtime tilo-launcher app tilo-app-package tilo-runtime-bundle \
            tilo-model-gateway tilo-ush tilo-control fs; do
    [[ -f $bin/$name ]] || die "missing $bin/$name (run without --no-build)"
    # A build handed over is already executable, and its files are its owner's: only a build
    # this account made is given the bit.
    [[ -x $bin/$name ]] || chmod +x "$bin/$name"
done
# The session starts its audio service as a program beside it: without it, the dev session is a
# desktop with no sound, which is a broken session rather than a smaller one.
[[ -f $bin/tilo-audio ]] \
    || die "missing $bin/tilo-audio: the session would start without it (run without --no-build)"
[[ -x $bin/tilo-audio ]] || chmod +x "$bin/tilo-audio"
# A builder of another architecture builds programs this machine cannot run.
case $(uname -m) in
    x86_64) machine='X86-64' ;;
    aarch64) machine='AArch64' ;;
    *) machine= ;;
esac
if [[ -n $machine ]] && ! readelf -hW "$bin/tilo-session" | grep -q "Machine:.*$machine"; then
    die "$bin/tilo-session is not built for $(uname -m): build on a builder of this architecture"
fi
[[ -f $thin/libruntime_dylib.so && -f $thin/runtime-engines ]] \
    || die "no thin-app build in $thin (run without --no-build)"
# A build without the env-runtime trees ships none (nested-session-build.sh).
[[ -f $build_out/env-runtime/publisher.hex ]] \
    || say "no env-runtime in $build_out/env-runtime: Terminal opens no shell in this session"
# Each session gets a private session bus (dist/dev/session-bus.sh). Tilo OS
# hosts have no dbus-daemon of their own; the build carries the build
# environment's (nested-session-bus, or a dbus-daemon from older builds).
session_bus=$repo_root/dist/dev/session-bus.sh
if ! dbus_daemon=$(command -v dbus-daemon); then
    dbus_daemon=$bin/nested-session-bus
    [[ -f $dbus_daemon ]] || dbus_daemon=$bin/dbus-daemon
    [[ -f $dbus_daemon ]] || die "no dbus-daemon on PATH and no nested-session-bus in $bin (run without --no-build)"
    chmod +x "$dbus_daemon"
fi

# The product fonts: the session sets text in them from a `fonts/` directory
# beside its executable, and the runtime bundle carries the same catalog. They
# are pinned artifacts the catalog tool materializes; the build materialized them already
# (dist/dev/nested-session-build.sh), so a session started where nothing is reachable reads
# those and fetches nothing.
fonts=$state/fonts
rm -rf "$fonts"
font_root=()
[[ ! -d $build_out/fonts ]] || font_root=(TILO_FONT_CATALOG_ROOT="$build_out/fonts")
env "${font_root[@]}" python3 "$repo_root/tools/font-catalog.py" prepare \
    "$repo_root/crates/ui/ui-core/assets/fonts" "$fonts" --scope fixtures
ln -sfn "$fonts" "$bin/fonts"

# --- 2. Plans -------------------------------------------------------------------
# The plan of every built app names the runtime they link, whichever of them
# (possibly none) this session installs. The catalogue knows a tilolang app by
# `tl-<directory>`, and its entry names the runtime the app runs on; a package named by its path
# is in no catalogue, and its build below names the runtime itself.
plan_apps=("${selected[@]}")
for name in "${tl_apps[@]}"; do [[ $name == */* ]] || plan_apps+=("tl-$name"); done
plan=$state/plan.json
python3 "$repo_root/tools/apps/app_release.py" --apps "${plan_apps[*]-}" > "$plan"

# --- 3. Keys -----------------------------------------------------------------
keys=$state/keys
mkdir -p "$keys"
chmod 700 "$keys"
identity=$keys/publisher.json
[[ -f $identity ]] || "$bin/tilo-runtime-bundle" key generate --out "$identity" >/dev/null
pubkey=$("$bin/tilo-runtime-bundle" key pubkey --identity "$identity")
[[ $pubkey =~ ^[0-9a-fA-F]{64}$ ]] || die "cannot read the development publisher key"
trust=$keys/runtime-publishers.txt
printf '%s\n' "$pubkey" > "$trust"

# --- 4. Runtime bundle --------------------------------------------------------
# The device's own store holds the runtimes every session on the device launches apps on;
# `TILO_APPS_DATA_DIR` names it (the walk shares one across a version's sessions), else the
# session's state is its own device's store, as a developer's one-command session is. A runtime
# lives there and nowhere else: the launcher and the daemon resolve `runtimes/<version>` below
# the store, and a root a caller inherited is not a second place to bake them.
app_store=${TILO_APPS_DATA_DIR:-$state/apps}
runtimes=$app_store/runtimes
mkdir -p "$runtimes"
needed_std=$(readelf -dW "$thin/libruntime_dylib.so" | sed -n 's/.*Shared library: \[\(libstd-[^]]*\)\].*/\1/p')
rust_libstd=$thin/$needed_std
[[ -n $needed_std && -f $rust_libstd ]] || die "the build carries no $needed_std beside the runtime"
# Read the whole cache listing: an early exit would fail the pipeline on SIGPIPE.
keyboard_library=$(ldconfig -p | awk '/libxkbcommon\.so\.0 .*(x86-64|AArch64)/ && !found {print $NF; found=1}')
[[ -f $keyboard_library ]] || die "libxkbcommon.so.0 is not installed"
runtime_libs=("$thin/libruntime_dylib.so" "$rust_libstd" "$keyboard_library")
while IFS= read -r engine; do runtime_libs+=("$thin/$engine"); done < "$thin/runtime-engines"
release=$(jq -er '[.catalog[].runtime] | unique | if length == 1 then .[0] else error("apps require different runtimes") end | sub("^tilo-runtime/"; "")' "$plan")
runtime_key=$( { printf '%s\n' "$release" "$pubkey"; sha256sum "${runtime_libs[@]}" "$repo_root/os/scripts/bake-runtime-bundle.sh"; } | sha256sum | cut -c1-64)
runtime_version=
if [[ -f $runtimes/.key && $(<"$runtimes/.key") == "$runtime_key" && -f $runtimes/.version ]]; then
    runtime_version=$(<"$runtimes/.version")
    [[ -f $runtimes/$runtime_version/bundle.toml ]] || runtime_version=
fi
if [[ -z $runtime_version ]]; then
    say "baking the runtime bundle"
    rm -rf "$state/work/runtime"
    mkdir -p "$state/work"
    OUT_DIR="$state/work/runtime" RUNTIME_RELEASE="$release" FROM=/ \
        VERSION_OUT="$state/work/runtime-version" ARCH="$(uname -m)" \
        IDENTITY_JSON="$identity" BUNDLE_BIN="$bin/tilo-runtime-bundle" \
        FONT_CATALOG_ROOT="$fonts" EXTRA_LIBS="${runtime_libs[*]}" \
        "$repo_root/os/scripts/bake-runtime-bundle.sh"
    runtime_version=$(<"$state/work/runtime-version")
    find "$runtimes" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
    mv "$state/work/runtime/tilo-runtime/$runtime_version" "$runtimes/$runtime_version"
    rm -rf "$state/work/runtime"
    printf '%s\n' "$runtime_version" > "$runtimes/.version"
    printf '%s\n' "$runtime_key" > "$runtimes/.key"
fi
runtime_id=tilo-runtime/$runtime_version

# The version of the tilolang runtime bundle this session bakes, before any package is built:
# a function of this tree's standard library and the Tilo runtime above
# (tools/apps/tilolang_packages.sh). Every package below names it, rather than whatever default
# the `tilolang` binary carries: that binary is a piece main may have built at another commit,
# and a package that named its runtime would not run on this session's.
tilolang_bin=$thin/tilolang-process
tilolang_version=
if [[ -f $tilolang_bin ]]; then
    # shellcheck source=/dev/null
    . "$repo_root/tools/apps/tilolang_packages.sh"
    tilolang_version=$(tilolang_runtime_version "$repo_root" "$runtime_id") \
        || die "cannot read the tilolang runtime version"
fi

# The tilolang apps among `--apps`: each is built into its signed package against the runtimes
# above, as an app walk builds `apps/tl/<name>` (`tilolang build --locked`), and installed with
# the packages handed in with `--install-tapp` below.
for name in "${tl_apps[@]}"; do
    dir=$(tl_dir "$name")
    [[ -x $bin/tilolang ]] || die "no $bin/tilolang to build $dir with (run without --no-build)"
    say "building the tilolang app $name"
    out=$state/work/tl-apps/${name//\//-}
    rm -rf "$out"
    mkdir -p "$out"
    build_args=(--out "$out" --tilo-runtime "$runtime_id" --identity "$identity")
    [[ -z $tilolang_version ]] \
        || build_args+=(--tilolang-runtime "tilolang/$tilolang_version")
    "$bin/tilolang" build --locked "$dir" --search "$repo_root/apps/tl" "${build_args[@]}" \
        || die "could not build $dir"
    # The build writes the app's package beside those of the packages it uses (Notes'
    # Discussion, Settings' Files): every one is installed, so the app is there to open, and a
    # package two apps use once.
    built=()
    mapfile -t built < <(find "$out" -maxdepth 1 -name '*.tapp' | sort)
    (( ${#built[@]} )) || die "$dir built no package"
    for tapp in "${built[@]}"; do
        seen=
        for kept in "${install_tapps[@]}"; do
            [[ $(basename "$kept") == $(basename "$tapp") ]] && seen=1
        done
        [[ -n $seen ]] || install_tapps+=("$tapp")
    done
done

# The tilolang runtime bundle: the binary every tilolang app's entrypoint
# executes (crates/lang/tilolang-process/tilo-runtime.toml), built against the runtime above
# and signed with the same key. Its version is the one read above, and `tilolang run` reads it
# from .tilolang-version. It holds the binaries alone (--binaries-only): the launcher runs it on
# the app's runtime, whose loader and libraries it links, so a loader set of its own is never
# read.
if [[ -f $tilolang_bin ]]; then
    tilolang_key=$( { printf '%s\n' binaries-only "$tilolang_version" "$runtime_version" "$pubkey"; sha256sum "$tilolang_bin"; } | sha256sum | cut -c1-64)
    if [[ ! -f $runtimes/.tilolang-key || $(<"$runtimes/.tilolang-key") != "$tilolang_key" \
          || ! -f $runtimes/$tilolang_version/bundle.toml ]]; then
        say "baking the tilolang runtime bundle"
        mkdir -p "$state/work"
        tilolang_bake_runtime "$bin/tilo-runtime-bundle" "$tilolang_bin" \
            "$bin/tilolang-std" "$repo_root" \
            "$identity" "$state/work/tilolang" "$tilolang_version" \
            || die "could not bake the tilolang runtime bundle"
        rm -rf "$runtimes/$tilolang_version"
        mv "$state/work/tilolang" "$runtimes/$tilolang_version"
        printf '%s\n' "$tilolang_key" > "$runtimes/.tilolang-key"
    fi
    printf '%s\n' "$tilolang_version" > "$runtimes/.tilolang-version"
    # Pinned (runtime_bundle::gc's .pins/<version>): no installed package names
    # it until the first `tilolang dev`, and the collection after each app
    # install below would otherwise take it away.
    mkdir -p "$runtimes/.pins"
    : > "$runtimes/.pins/$tilolang_version"
fi

# --- 5. Session environment ----------------------------------------------------
if ((software)); then
    # Lavapipe's loader manifest, where the Vulkan loader looks for drivers.
    lavapipe=
    for dir in /etc/vulkan/icd.d /usr/share/vulkan/icd.d /usr/local/share/vulkan/icd.d; do
        for icd in "$dir/lvp_icd.$(uname -m).json" "$dir/lvp_icd.json"; do
            [[ -z $lavapipe && -f $icd ]] && lavapipe=$icd
        done
    done
    [[ -n $lavapipe ]] || die "--software needs Mesa's lavapipe (no lvp_icd.json under */vulkan/icd.d)"
    # The loader of the session, and of every app it launches (they follow a
    # compositor pinned to lavapipe), loads this driver alone; wgpu takes its
    # adapter. An empty TILO_DMABUF_DEVICE advertises no render node, so the
    # session never opens /dev/dri to probe one.
    export VK_DRIVER_FILES=$lavapipe VK_ICD_FILENAMES=$lavapipe WGPU_ADAPTER_NAME=llvmpipe
    export TILO_DMABUF_DEVICE=
    # The window a nested session draws into is GL (EGL on the host's Wayland
    # socket): Mesa's software rasteriser for it too, handing the host shared
    # memory rather than a buffer of this machine's GPU.
    export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
fi

for dir in home config data state cache identity; do mkdir -p "$state/$dir"; done
mkdir -p -m 700 "$state/secrets"
export HOME=$state/home
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data
export XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache
# A Tilo login names its own desktop (`/usr/libexec/tilo-session` exports
# `XDG_CURRENT_DESKTOP=tilo`), and the image installs the portal's own
# implementation description and preference beside the frontend's. A session
# started from a build provides both the way the image does, so
# xdg-desktop-portal asks this session for the file chooser, the account sheet
# and the rest, instead of falling back to a host desktop's gtk one (which an
# image without a display cannot run).
export XDG_CURRENT_DESKTOP=tilo
portal=$state/data/xdg-desktop-portal
mkdir -p "$portal/portals" "$state/config/xdg-desktop-portal"
cp "$repo_root/os/usr/share/xdg-desktop-portal/tilo-portals.conf" "$portal/"
cp "$repo_root/os/usr/share/xdg-desktop-portal/tilo-portals.conf" "$state/config/xdg-desktop-portal/"
cp "$repo_root/os/usr/share/xdg-desktop-portal/portals/tilo.portal" "$portal/portals/"
export XDG_DATA_DIRS=$state/data:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}
export TILO_IDENTITY_ROOT=$state/identity
export TILO_APPS_DATA_DIR=$app_store
# The session's system store (below), as /usr/share/tilo-apps is a device's.
system_store=$state/system
export TILO_APPS_SYSTEM_DIR=$system_store
export TILO_RUNTIME_BUNDLE_DIR=$runtimes
# Verified once here, as installing a runtime does on a device, leaving the
# record a launch reads: the first app started in this state does not hash the
# whole runtime on its way to its first frame.
"$bin/tilo-runtime-bundle" verify --record --require-signature "$runtimes/$runtime_version" >/dev/null \
    || die "the runtime bundle $runtime_version does not verify"
export TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE=$trust
export TILO_LAUNCHER_BIN=$bin/tilo-launcher
# A development session: the session hands a running tilolang app each
# reinstall of its package, verified as a launch is, so `tilolang dev` swaps a
# new build in without a restart
# (crates/core/tilo-runtime/src/device/processes.rs). A shipped session ignores it.
export TILO_LAUNCHER_LIVE_MODULES=1
# A development session logs warnings and errors unless RUST_LOG says
# otherwise: a shipped session logs errors only, and a watch that could not
# start or a catalogue that did not settle would leave no trace here.
export RUST_LOG=${RUST_LOG:-warn}
# The interfaces this build of the system provides, not the host's: on a Tilo
# host /usr/share/tilo/system-interfaces.toml is that image's, which may be
# newer or older than the apps built here.
export TILO_SYSTEM_INTERFACES=$repo_root/os/usr/share/tilo/system-interfaces.toml
# This session runs inside another desktop, so it owns no machine of the one it
# runs on: `TILO_MACHINE=hosted` is the one answer every service that acts on
# the machine reads (tilo_paths::machine). With it, nothing here asks this
# machine's VPN helper to change its kill switch, follows its NetworkManager or
# BlueZ, holds its logind or UPower, registers an agent on its system bus or
# joins its systemd user manager's session target; and the programs the session
# starts (its apps above all, through the launcher) inherit the same answer
# rather than reaching for the desktop's daemons themselves. A caller that runs
# this session as its machine's own login says so (`TILO_MACHINE=owned`): then
# the machine's daemons are this session's, and the system bus it starts below
# is the one they are on.
[[ ${TILO_MACHINE:-} == owned ]] || export TILO_MACHINE=hosted
# This window's login still serves the person's cloud account folders: their files service is
# one per login, and this session is the login a developer is working in.
export TILO_CLOUD_SERVICE=1
# The desktop this window runs in names itself for the session's bar: a session
# hosted in a window says where the person's work really is, by that desktop's
# name rather than by an id nothing on the bar could read. `uname -n` is the
# kernel's answer, as `hostname` prints it, and needs no package of its own: the
# image a check's walk boots carries no `hostname`, and a guarded default does
# not make its absence silent in every session log.
if [[ ${TILO_MACHINE:-} != owned ]]; then
    export TILO_HOSTED_AT=${TILO_HOSTED_AT:-$(uname -n)}
fi
# The private D-Bus answers no Secret Service, so secrets (the collaboration
# channels' keys among them) go to the sealed file store a headless machine
# uses, in the state directory.
export TILO_SECRETS_DIR=$state/secrets
unset TILO_APPS_SYSTEM_PAYLOAD_DIR TILO_TEST_CONTROL TILO_STATE_PATH
if [[ -n $community ]]; then
    # The session reads its community site from this file instead of
    # /etc/tilo/community.toml and /usr/share/tilo/community.toml.
    printf 'site = "%s"\n' "$community" > "$state/community.toml"
else
    # A session nobody named a community for is a new device, not the person's
    # computer here: it reads its own empty site rather than whatever this
    # machine belongs to, so nothing it does lands in the machine's community
    # and nothing the machine belongs to is in front of it.
    printf 'site = ""\n' > "$state/community.toml"
fi
export TILO_COMMUNITY_CONFIG=$state/community.toml

# --- 6. System store -----------------------------------------------------------
# What a Tilo device's /usr/share/tilo-apps holds that the session's own store
# does not: the env-runtime every environment starts from, and its publisher
# as the store's trusted image publisher. Installed by the script the OS image
# and the session package install theirs with, once per build.
env_runtime_id=
[[ ! -f $build_out/env-runtime/publisher.hex ]] \
    || env_runtime_id=$(<"$build_out/env-runtime/env-runtime-$(uname -m).id")
if [[ -n $env_runtime_id && ! -d $system_store/pkgs/${env_runtime_id#tapp:} ]]; then
    say "installing the env-runtime $env_runtime_id"
    rm -rf "$system_store"
    env -u TILO_APPS_SYSTEM_DIR "$repo_root/os/scripts/install-env-runtime.sh" "$build_out/env-runtime" \
        "$system_store" "$system_store" "$bin/app"
fi

# The publishers whose apps this system ships as its own, which alone may ask for
# the system's settings (package_store::system_settings): this state's key, which
# signs the apps installed below, and the keys of the states whose packages it is
# handed. The key is generated for this state and never leaves it; like an image
# build, the list is written before any daemon starts, and is the store's own
# (not group- or world-writable), or the store refuses to read it.
mkdir -p "$system_store"
for key in ${app_publishers[@]+"${app_publishers[@]}"}; do
    [[ $key =~ ^[0-9a-fA-F]{64}$ ]] || die "--app-publisher $key is not a hex Ed25519 public key"
done
printf '%s\n' "$pubkey" ${app_publishers[@]+"${app_publishers[@]}"} > "$system_store/system-app-publishers.new"
chmod 0644 "$system_store/system-app-publishers.new"
mv -f "$system_store/system-app-publishers.new" "$system_store/system-app-publishers"

# --- 7. Apps -------------------------------------------------------------------
# The translations the build packed, where a device keeps the ones the person
# installed: the launcher binds this directory into every app it starts, so a
# session started here speaks its language in the apps it launches, as an
# installed device does, rather than showing each app in its source language.
language_packs=$state/data/tilo/language-packs
if [[ -d $build_out/language-packs ]]; then
    rm -rf "$language_packs"
    mkdir -p "$(dirname "$language_packs")"
    cp -a "$build_out/language-packs" "$language_packs"
fi
stamps=$state/stamps
mkdir -p "$stamps" "$TILO_APPS_DATA_DIR"
# The tree's apps are this session's image: installed into its system store, as
# os/scripts/pack-apps.sh installs a device's, so the launcher treats them as
# the image's own. The person's store keeps what they install themselves.
in_system_store() { env -u TILO_APPS_SYSTEM_DIR TILO_APPS_DATA_DIR="$system_store" "$@"; }
# The session is not running yet, so no device daemon is either: like an
# image build, every read and change below names the store it reads or writes
# (`--offline-store`). A read that names none asks the desktop's action API
# for the catalogues, which waits for a desktop that is not up.
installed=$(in_system_store "$bin/app" --offline-store "$system_store" list 2>/dev/null || true)
user_installed=$(env -u TILO_APPS_SYSTEM_DIR "$bin/app" \
    --offline-store "$TILO_APPS_DATA_DIR" list 2>/dev/null || true)
# The selected apps' catalog entries, read before the loop: a failing filter
# in a process substitution would install nothing and say nothing.
catalog=$(jq -r '.catalog[] | select(.name | IN($ARGS.positional[]))
    | [.name,.binary,.id,.version,.manifest] | @tsv' \
    --args ${selected[@]+"${selected[@]}"} < "$plan") \
    || die "cannot read the selected apps from $plan"
while IFS=$'\t' read -r name binary id version manifest; do
    [[ -n $name ]] || continue
    # A copy an earlier session installed into the person's store would start instead of the
    # image's. Removed with the system store in view, so the runtime the image's apps name stays.
    if grep -q "^$id " <<<"$user_installed"; then
        "$bin/app" --offline-store "$TILO_APPS_DATA_DIR" uninstall "$id" --keep-state >/dev/null
    fi
    built=$thin/$binary
    [[ -x $built ]] || die "missing app binary $built"
    work=$state/work/app-$name
    rm -rf "$work"
    mkdir -p "$work/payload/bin"
    install -pm 0755 "$built" "$work/payload/bin/$binary"
    surface=$repo_root/$(dirname "$manifest")/surface.json
    [[ -f $surface ]] && install -pm 0644 "$surface" "$work/payload/surface.json"
    staged=$work/manifest.toml
    sed "s|^\(identity  *= *\)\"ed25519:[0-9a-fA-F]*\"|\1\"ed25519:$pubkey\"|" \
        "$repo_root/$manifest" > "$staged"
    "$repo_root/os/scripts/stamp-runtime.sh" "$staged" "$runtime_id"
    python3 "$repo_root/tools/apps/app_package_isa.py" stage --arch "$(uname -m)" \
        --manifest "$staged" --binary "$work/payload/bin/$binary" --output "$staged"
    digest=$( (cd "$work" && find . -type f -print0 | sort -z | xargs -0 sha256sum) | sha256sum | cut -c1-64)
    if [[ -f $stamps/$name && $(<"$stamps/$name") == "$digest" ]] && grep -q "$id" <<<"$installed"; then
        rm -rf "$work"
        continue
    fi
    say "packaging and installing $id"
    tapp=$work/$name.tapp
    # A build for speed, larger than the distribution limit allows: the
    # session's store installs it, signed with the session's key, under the
    # local-build ceiling (package_store::size_limit).
    "$bin/tilo-app-package" pack --manifest "$staged" --payload "$work/payload" \
        --identity "$identity" --output "$tapp" --local-build >/dev/null
    # --force replaces the package of the same version; app data stays. The
    # main runtime is installed above; an optional one (Browser's Chromium
    # engine) is offered for download by the app itself.
    in_system_store "$bin/app" --offline-store "$system_store" install "$tapp" --allow-self-signed --force \
        --ignore-missing-runtime >/dev/null
    printf '%s\n' "$digest" > "$stamps/$name"
    rm -rf "$work"
done <<<"$catalog"
# The Browser's Chromium engine, signed with the session's key as the engine
# runtime its manifest requires (ui::webview::chromium::runtime's
# RUNTIME_VERSION), when the build staged one (nested-session-build.sh).
# Before the packages handed in with --install-tapp: the tilolang Browser among
# them pins this runtime, and its install is refused while the device lacks it.
# The catalogue's installs above name no engine, and collection removes a runtime
# that nothing names and nothing pinned. A session that installs no Browser, and
# is handed no package that could pin the engine, signs none: nothing it installs
# runs on it, and signing 350 MB is one of the longest steps of a first start.
engine_tree=$build_out/chromium-engine
wants_engine=0
if [[ " ${selected[*]-} " == *" browser "* ]] || ((handed_tapps)); then
    wants_engine=1
fi
# The tilolang apps' packages, the ones they use among them (an app that uses the Browser's
# package builds it beside its own).
for tapp in "${install_tapps[@]}"; do
    [[ $(basename "$tapp") != browser.tapp ]] || wants_engine=1
done
if ((wants_engine)) && [[ -x $engine_tree/tilo-chromium-host ]]; then
    engine_version=$(sed -n 's/^pub const RUNTIME_VERSION: &str = "\(.*\)";$/\1/p' \
        "$repo_root/crates/engines/tilo-webview/src/chromium/runtime.rs")
    [[ -n $engine_version ]] || die "the Chromium runtime names no RUNTIME_VERSION"
    # The engine's files as the build hashed them once (`nested-session-build.sh`): a session
    # that hashes the 350 MB tree on each start spends seconds of a person's start on it. A
    # build made before that stamp existed is hashed here, and the session after this one is
    # not.
    if [[ -f $build_out/chromium-engine.sha256 ]]; then
        engine_files=$(<"$build_out/chromium-engine.sha256")
    else
        engine_files=$( (cd "$engine_tree" && find . -type f -print0 | LC_ALL=C sort -z \
            | xargs -0 sha256sum) | sha256sum | cut -c1-64)
    fi
    engine_key=$( { printf '%s\n' "$engine_version" "$pubkey" "$engine_files"; } \
        | sha256sum | cut -c1-64)
    if [[ ! -f $runtimes/.engine-key || $(<"$runtimes/.engine-key") != "$engine_key" \
          || ! -f $runtimes/$engine_version/bundle.toml ]]; then
        say "signing the Chromium engine runtime $engine_version"
        rm -rf "$runtimes/$engine_version" "$state/work/engine"
        mkdir -p "$state/work/engine"
        cp -rp "$engine_tree" "$state/work/engine/chromium"
        "$bin/tilo-runtime-bundle" build --version "$engine_version" --arch "$(uname -m)" \
            --from / --include "$state/work/engine/chromium" \
            --identity "$identity" --out "$runtimes/$engine_version" >/dev/null \
            || die "the Chromium engine runtime did not sign"
        rm -rf "$state/work/engine"
        printf '%s\n' "$engine_key" > "$runtimes/.engine-key"
    fi
    # Built here from no package, as a runtime built on a device is: pinned, so the
    # collection after each install below keeps it until the Browser that names it
    # is installed.
    "$bin/app" --offline-store "$TILO_APPS_DATA_DIR" runtime pin "$engine_version" >/dev/null
fi

# The runtime this session baked is the one its apps were built against and name: pinned
# while they install, so a collection after an install — a runtime package's, whose payload is
# hundreds of megabytes — keeps it for them.
"$bin/app" --offline-store "$TILO_APPS_DATA_DIR" runtime pin "$runtime_version" >/dev/null

# A package pins the modules of the apps it uses and leaves them out: each installs after them.
# A walk that hands no packages installs none.
install_order=
if ((${#install_tapps[@]})); then
    install_order=$(python3 -I "$repo_root/tools/apps/tapp_install_order.py" --ids "${install_tapps[@]}") \
        || die "cannot read the manifests of the packages to install"
    # Bash folds adjacent tabs in IFS. A runtime package leaves both runtime columns empty,
    # so use a non-whitespace separator to keep its path in the fourth column.
    install_order=${install_order//$'\t'/$'\x1f'}
fi
while IFS=$'\x1f' read -r pkg_id pkg_runtime pkg_entry tapp; do
    [[ -n $tapp ]] || continue
    [[ -f $tapp ]] || die "no package $tapp"
    name=$(basename "$tapp")
    # A package runs only on the runtimes it names: this session's Tilo runtime build, and, for
    # a tilolang app, the language runtime it bakes. One built for another session's (an earlier
    # build of this state's, kept across a session that changed the runtimes) is installed
    # again, and a build that names another runtime than this session's is from a reused build.
    declares_session=
    if [[ $pkg_runtime == "$runtime_id" ]] \
        && { [[ -z $pkg_entry ]] \
             || [[ $pkg_entry == "$runtime_id" || $pkg_entry == "tilolang/$tilolang_version" ]]; }; then
        declares_session=1
    fi
    # A package this state already installed, unchanged since, is not installed again: a walk
    # prepares its session and then starts it, and the same packages are handed to both. The
    # stamp is the package's own bytes: the build writes a fresh file for an unchanged app, so
    # its size and time say nothing about whether the store already holds it.
    handed_key=$(sha256sum "$tapp" | cut -d' ' -f1)
    if [[ -n $declares_session && -n $pkg_id && -f $stamps/handed-$name \
          && $(<"$stamps/handed-$name") == "$handed_key" ]] \
        && grep -q "^$pkg_id " <<<"$user_installed"; then
        continue
    fi
    say "installing $name"
    # An app can be installed before its runtime. The launcher checks it when the app starts.
    "$bin/app" --offline-store "$TILO_APPS_DATA_DIR" install "$tapp" --allow-self-signed --force \
        --ignore-missing-runtime >/dev/null
    printf '%s\n' "$handed_key" > "$stamps/handed-$name"
done <<<"$install_order"

((prepare_only)) && { say "prepared $state"; exit 0; }

# --- 8. Run ---------------------------------------------------------------------
if ((exact_runtime)); then
    # The seat's own directory, and never one planted at its name: everything
    # the session serves lives under it.
    [[ -L $runtime ]] && die "refusing runtime directory $runtime: it is a symlink"
    if [[ -e $runtime && ! -O $runtime ]]; then
        die "refusing runtime directory $runtime: it is not this user's"
    fi
    mkdir -p -m 700 "$runtime"
fi
if ((own_runtime_base)); then
    # This user's own directory, and never one planted at its name: everything
    # the session serves lives under it.
    [[ -L $runtime_base ]] && die "refusing runtime directory $runtime_base: it is a symlink"
    if [[ -e $runtime_base && ! -O $runtime_base ]]; then
        die "refusing runtime directory $runtime_base: it is not this user's"
    fi
    mkdir -p -m 700 "$runtime_base"
fi
if ((exact_runtime)); then
    # A directory a device's daemon answers in is the machine's, and the session starts beside
    # it as its shell: the socket the daemon answers on stays where it is.
    machine_daemon_answers_in "$runtime" || empty_runtime
    mkdir -p -m 700 "$runtime"
elif machine_daemon_answers_in "$runtime"; then
    # The same, for a runtime beside the seat: the daemon that serves this session made it.
    mkdir -p -m 700 "$runtime"
else
    # A prior killed session can leave FUSE mounts (doc, gvfs, files/mount) behind.
    for mp in "$runtime/doc" "$runtime/gvfs" "$state/state/tilo/files/mount"; do
        fusermount3 -uz "$mp" 2>/dev/null || fusermount -uz "$mp" 2>/dev/null || umount -l "$mp" 2>/dev/null || true
    done
    rm -rf "$runtime"
    mkdir -m 700 "$runtime"
fi
export XDG_RUNTIME_DIR=$runtime
control=$runtime/control.sock
children=()
# Stop the process groups the given children lead: each child leads its own
# group, so apps the session started go too, and so does the session itself when
# the child that started it (its session bus) has already gone.
stop_groups() {
    local pid
    for pid in "$@"; do kill -TERM -- "-$pid" 2>/dev/null || true; done
    # A compositor whose main loop is stuck never acts on SIGTERM.
    local tries=50
    while ((tries--)); do
        local alive=0
        for pid in "$@"; do kill -0 -- "-$pid" 2>/dev/null && alive=1; done
        ((alive)) || break
        sleep 0.1
    done
    for pid in "$@"; do kill -KILL -- "-$pid" 2>/dev/null || true; done
    for pid in "$@"; do wait "$pid" 2>/dev/null || true; done
}
cleanup() {
    # A second signal (the pair stops its whole group, then stops this
    # script again) must not cut the cleanup short and leave the session up.
    trap '' INT TERM HUP
    stop_groups "${children[@]}"
    [[ -z ${lifeline:-} ]] || kill "$lifeline" 2>/dev/null || true
    rm -f "$pidfile"
    # A session ends by unmounting the files it served for apps, and one that
    # was killed outright leaves a process of its own that does it for it.
    # A directory a device's daemon answers in is the machine's: the daemon that
    # serves the next session keeps it, and the socket in it. A seat is emptied
    # rather than removed, and a further device's runtime beside it stays.
    if ((exact_runtime)); then
        empty_runtime
    elif ! machine_daemon_answers_in "$runtime"; then
        rm -rf "$runtime" 2>/dev/null || true
    fi
    # A runtime base this script made in /tmp goes with it.
    if ((own_runtime_base)); then rmdir "$runtime_base" 2>/dev/null || true; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
if ((until_stdin_closes)); then
    kill "$early_lifeline" 2>/dev/null || true
    # A job in the background reads /dev/null unless told otherwise: stdin goes to it as fd 3.
    exec 3<&0
    { cat <&3 >/dev/null; kill -TERM $$; } &
    lifeline=$!
    exec 3<&-
fi
printf '%s\n' "$$" > "$pidfile"
logs=$state/logs
mkdir -p "$logs"

# Until the socket is there, or the process that serves it ended: how long it
# takes is the machine's load, not a sign that it failed.
wait_for_socket() {
    local path=$1 pid=$2
    until [[ -S $path ]]; do
        kill -0 "$pid" 2>/dev/null || return 1
        sleep 0.1
    done
}

# The programs this session runs that a swap restarts alone (`cargo headless swap NAME`): each is
# started by its function, which leaves the process group it leads in `started_group`, and kept
# under its name, so an edit to one restarts that one and the rest of the session stays up.
declare -A program_group=() program_start=()
start_program() {
    local name=$1
    started_group=
    "${program_start[$name]}" || return 1
    program_group[$name]=$started_group
    children+=("$started_group")
}
# The swap puts the rebuilt program in place, names it in $state/restart-program and signals this
# script (its pid is in session.json): the program is stopped and started again from the build,
# and the file is removed once it answers, or left as restart-program.failed with the reason.
restart_requested=0
trap 'restart_requested=1' USR1
# The services the session runs as its own children (tilo-service's `Process`), which it starts
# again from the same path when one ends: a restart stops the running one and waits for the next.
session_services="tilo-audio"
restart_session_service() {
    local name=$1 group=${program_group[tilo-session]} old new pid tries=200
    old=$(pgrep -x -g "$group" "$name" | tr '\n' ' ' || true)
    if [[ -z $old ]]; then
        echo "this session runs no $name (see $logs)" > "$state/restart-program.failed"
        return 0
    fi
    say "restarting $name on the new build"
    pkill -TERM -x -g "$group" "$name" || true
    while ((tries--)); do
        new=$(pgrep -x -g "$group" "$name" | tr '\n' ' ' || true)
        for pid in $new; do
            [[ " $old " == *" $pid "* ]] || { say "$name started again"; return 0; }
        done
        sleep 0.1
    done
    echo "the session did not start $name again (see $logs)" > "$state/restart-program.failed"
}
restart_program() {
    local request=$state/restart-program name group kept=()
    [[ -f $request ]] || return 0
    name=$(<"$request")
    rm -f "$request.failed"
    if [[ " $session_services " == *" $name "* && -n ${program_group[tilo-session]:-} ]]; then
        restart_session_service "$name"
        rm -f "$request"
        return 0
    fi
    # The daemon starts the shell and holds its link (`shells#start`): a new daemon serves no
    # shell the old one started, so the shell goes and comes back with it. The shell records the
    # workspace's file daemon's pid when it starts (`TILO_FILES_ENDPOINT_PID`), and starts the
    # cloud accounts' one itself, so it comes back with `fs` too.
    local programs=() program
    case $name in
        tilo-runtime) programs=(tilo-runtime tilo-session) ;;
        fs) programs=(fs tilo-session) ;;
        *) programs=("$name") ;;
    esac
    local have=()
    for program in "${programs[@]}"; do
        [[ -n ${program_start[$program]:-} ]] && have+=("$program")
    done
    programs=("${have[@]}")
    if [[ ${programs[0]:-} == tilo-session && $name != tilo-session || -z ${programs[0]:-} ]]; then
        echo "this session runs no $name of its own to restart" > "$request.failed"
        rm -f "$request"
        return 0
    fi
    say "restarting ${programs[*]} on the new build"
    local groups=()
    for program in "${programs[@]}"; do groups+=("${program_group[$program]}"); done
    stop_groups "${groups[@]}"
    say "stopped ${programs[*]}"
    for pid in "${children[@]}"; do [[ " ${groups[*]} " == *" $pid "* ]] || kept+=("$pid"); done
    children=("${kept[@]}")
    for program in "${programs[@]}"; do
        start_program "$program" && continue
        echo "$program did not start again (see $logs)" > "$request.failed"
        break
    done
    say "${programs[*]} started again"
    rm -f "$request"
}

if ((fresh_desktop)); then
    say "forgetting the saved desktop"
    rm -rf "$XDG_CONFIG_HOME"/tilo/state.json "$XDG_CONFIG_HOME"/tilo/state.json.* \
        "$XDG_CONFIG_HOME"/tilo/state.owner.json "$XDG_CONFIG_HOME"/tilo/state.automerge*
fi

# This computer's device daemon, started first, as the person's own service starts it: it keeps
# the person's workspaces, founds the development person when there is none yet, and starts the
# desktop below as their shell, handing it the link the desktop reaches its workspaces on. The
# daemon and the shell it starts write to the session's log, as a device's journal holds both.
: > "$logs/session.log"
if [[ ${TILO_SESSION_MACHINE_DAEMON:-} == 1 ]]; then
    # The machine serves this computer's device daemon, as Tilo OS's system unit does, and the
    # login hands this session the connection it claims its link on (`TILO_SHELL_LINK_FD`):
    # this starts none.
    say "the machine serves this session's device daemon"
else
    # shellcheck source=dist/dev/device-daemon.sh
    . "$repo_root/dist/dev/device-daemon.sh"
    say "starting the device daemon (log: $logs/session.log)"
    start_daemon() {
        # A daemon stopped for a restart may leave its socket, which the start waits to appear.
        rm -f "$XDG_RUNTIME_DIR/tilo/native.sock"
        start_device_daemon "$bin" "$logs/session.log" || return 1
        started_group=$device_daemon_pid
    }
    program_start[tilo-runtime]=start_daemon
    start_program tilo-runtime || die "the device daemon did not start"
fi

# --- The session's own desktop ------------------------------------------------
mkdir -p "$runtime/tilo/services"
chmod 700 "$runtime/tilo" "$runtime/tilo/services"
if ((serve_system_bus)); then
    # The session's own system bus. A device's systemd starts the machine's
    # authorities on it; a machine with no systemd (a check's VM) starts them
    # here.
    mkdir -p "$runtime/dbus"
    setsid "$dbus_daemon" --session --address="unix:path=$runtime/dbus/system_bus_socket" \
        --nofork --nopidfile > "$logs/system-bus.log" 2>&1 &
    children+=("$!")
    wait_for_socket "$runtime/dbus/system_bus_socket" "$!" \
        || die "the session's system bus did not start (see $logs/system-bus.log)"
    # The power authorities Settings reads on the system bus: UPower's manager
    # and display device, and power-profiles-daemon's profiles. This machine has
    # no battery or platform profile behind them and no polkit to answer a real
    # upowerd's first call, so the tree's fake serves both interfaces, as a
    # machine with no battery reports to them.
    [[ -x $bin/fake-power ]] \
        || die "missing $bin/fake-power (this session serves its machine's system bus; run without --no-build)"
    setsid "$bin/fake-power" --bus "$DBUS_SYSTEM_BUS_ADDRESS" > "$logs/power.log" 2>&1 &
    children+=("$!")
fi
: > "$logs/model-gateway.log"
start_model_gateway() {
    local socket=$runtime/tilo/services/model-gateway.sock
    rm -f "$socket"
    setsid "$bin/tilo-model-gateway" serve --socket "$socket" >> "$logs/model-gateway.log" 2>&1 &
    started_group=$!
    wait_for_socket "$socket" "$started_group"
}
program_start[tilo-model-gateway]=start_model_gateway
start_program tilo-model-gateway || die "model gateway did not start (see $logs/model-gateway.log)"

# The ush supervisor Terminal asks for its shells, started as its user unit
# starts it: the unit's own command line and environment, with %t the
# session's runtime directory and the unit's binary this build's. systemd's
# socket activation and sandboxing directives are not reproduced; the
# supervisor binds the unit's socket itself.
ush_unit=$repo_root/os/usr/lib/systemd/user/tilo-ush.service
ush_service=$ush_unit
ush_listener=${ush_unit%.service}.socket
# The machine daemon asks the primary login at the device unit's address.
# Other simulated devices sharing the uid each keep their private listener.
if [[ ${TILO_NESTED_SESSION_ON_T:-} == 1 && ${TILO_SESSION_MACHINE_DAEMON:-} == 1 && $runtime == "/run/user/$UID" ]]; then
    ush_service=$repo_root/os/etc/systemd/user/tilo-ush.service.d/50-device.conf
    ush_listener=$repo_root/os/etc/systemd/user/tilo-ush.socket.d/50-device.conf
fi
ush_unit_bin=/usr/libexec/tilo-ush
unit_word() {
    local word=${1//%t/$runtime}
    word=${word//%U/$UID}
    [[ $word == "$ush_unit_bin" ]] && word=$bin/tilo-ush
    [[ $word == *=$ush_unit_bin ]] && word=${word%"$ush_unit_bin"}$bin/tilo-ush
    printf '%s\n' "$word"
}
ush_command=() ush_env=()
for word in $(sed -n 's/^ExecStart=//p' "$ush_service"); do ush_command+=("$(unit_word "$word")"); done
for word in $(sed -n 's/^Environment=//p' "$ush_unit"); do ush_env+=("$(unit_word "$word")"); done
[[ ${ush_command[0]:-} == "$bin/tilo-ush" ]] || die "$ush_unit does not start $ush_unit_bin"
ush_socket=$(unit_word "$(sed -n 's/^ListenStream=//p' "$ush_listener" | tail -n 1)")
ush_link=$(unit_word "$(sed -n 's/^Symlinks=//p' "$ush_listener")")
: > "$logs/ush.log"
start_ush() {
    rm -f "$ush_socket"
    if [[ -n $ush_link ]]; then
        ln -sfn "$ush_socket" "$ush_link"
    fi
    env "${ush_env[@]}" setsid "${ush_command[@]}" >> "$logs/ush.log" 2>&1 &
    started_group=$!
    wait_for_socket "$ush_socket" "$started_group"
}
program_start[tilo-ush]=start_ush
start_program tilo-ush || die "the ush supervisor did not start (see $logs/ush.log)"

# The session's sound: pipewire with wireplumber over it and the pulse socket
# apps speak to, as a Tilo device runs it, owned by this session. The session's
# own, not the host's, so its volume and its silence are the session's and
# nothing it plays is heard on the machine running it. A headless session has
# no speakers, so it gets one null sink: an output with a name and a level to
# show and change.
# The machine's own cards and Bluetooth are the host's, and its PipeWire holds
# them. WirePlumber's hardware monitors would open those devices in this
# session, find them taken, and retry without pause: nearly half a core spent
# for as long as the session runs. Its session manager still runs (default
# nodes, volume, routing); it just has no hardware to enumerate.
# Sound is optional and comes and goes: a machine that has no audio server (a
# check or an agent in a build container) starts the desktop all the same, its
# sound controls saying there is no audio device, and the session's audio
# service picks a server up when one appears.
if ! command -v pipewire >/dev/null; then
    say "no pipewire on PATH: this session runs without sound"
else
    if command -v wireplumber >/dev/null; then
        wireplumber_config=$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d
        mkdir -p "$wireplumber_config"
        cat > "$wireplumber_config/50-nested-session.conf" <<'WIREPLUMBER'
wireplumber.profiles = {
  main = {
    hardware.audio = disabled
    hardware.bluetooth = disabled
  }
}
WIREPLUMBER
    fi
    setsid pipewire > "$logs/pipewire.log" 2>&1 &
    pipewire_pid=$!
    children+=("$pipewire_pid")
    if wait_for_socket "$runtime/pipewire-0" "$pipewire_pid"; then
        if command -v pipewire-pulse >/dev/null; then
            setsid pipewire-pulse > "$logs/pipewire-pulse.log" 2>&1 &
            children+=("$!")
            wait_for_socket "$runtime/pulse/native" "$!" \
                || say "the session's pulse socket did not start: applications that speak PulseAudio have none (see $logs/pipewire-pulse.log)"
        else
            say "no pipewire-pulse on PATH: applications that speak PulseAudio have no socket"
        fi
        if command -v wireplumber >/dev/null; then
            setsid wireplumber > "$logs/wireplumber.log" 2>&1 &
            children+=("$!")
            if command -v wpctl >/dev/null; then
                for ((try = 0; try < 100; try++)); do
                    wpctl status >/dev/null 2>&1 && break
                    sleep 0.05
                done
            fi
        fi
        if command -v pw-cli >/dev/null; then
            pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=tilo-sink
    node.description="Session output" media.class=Audio/Sink object.linger=true
    audio.position=[ FL FR ] }' > "$logs/pipewire-null-sink.log" 2>&1 \
                || say "the session's sound has no output to show (see $logs/pipewire-null-sink.log)"
        else
            say "no pw-cli on PATH: the session's sound has no output of its own to show"
        fi
    else
        say "the session's pipewire did not start: this session runs without sound (see $logs/pipewire.log)"
    fi
fi

# The session's own window is 1280x720 by default, too small for the task
# centre, which drops a card that does not fit: 1280x800 unless the caller
# chose a size.
if ((headless)); then
    export TILO_HEADLESS_SIZE=${TILO_HEADLESS_SIZE:-1280x800}
else
    # In the host's logical pixels (the session opens its window so), which
    # looks the same on a desktop at any scale without asking that desktop.
    export TILO_WINIT_SIZE=${TILO_WINIT_SIZE:-1280x800}
fi

# The host desktop reads a Wayland client's namespaces to admit it, which
# the kernel hides once the nested session makes itself non-dumpable (it does
# as it loads its device key, before its window connects): a dumpable helper
# connects for it and hands the connection over as WAYLAND_SOCKET.
host_client=()
if ((headless)); then
    backend=(--backend headless --size "$TILO_HEADLESS_SIZE")
    for output in ${TILO_HEADLESS_OUTPUTS:-}; do
        backend+=(--output "$output")
    done
    if [[ -n ${TILO_HEADLESS_PANEL_MM:-} ]]; then
        backend+=(--panel-mm "$TILO_HEADLESS_PANEL_MM")
        density=", ${TILO_HEADLESS_PANEL_MM} mm panel"
    elif [[ -n ${TILO_HEADLESS_SCALE:-} ]]; then
        backend+=(--scale "$TILO_HEADLESS_SCALE")
        density=" at ${TILO_HEADLESS_SCALE}x"
    else
        density=""
    fi
    display_env=(-u WAYLAND_DISPLAY -u DISPLAY)
    say "starting the session headless at ${TILO_HEADLESS_SIZE}${density} (log: $logs/session.log)"
else
    backend=(--backend nested --size "$TILO_WINIT_SIZE")
    display_env=(-u DISPLAY -u WAYLAND_DISPLAY)
    host_client=(python3 -I "$repo_root/dist/dev/host-wayland.py" "$host_display")
    say "starting the nested session at ${TILO_WINIT_SIZE} logical pixels, at the desktop's scale (log: $logs/session.log)"
    # The helper's connection is a descriptor of this process tree: the session sends it to the
    # device daemon with its start (`shells#start`), and the daemon starts the shell with it and
    # with the link the shell reaches its workspaces on.
    say "the session asks the device daemon to start it: it gets a link to the daemon's workspaces"
fi
# The person's own workspace, served as a Tilo device serves it (`fs.service` at
# /var/workspace): the Files app's windowless endpoint on the record route, and the mounted
# folder a file uploaded in Files lands in. A machine that already serves the person's
# workspace — a device's service, or a walk that starts one as a device does — hands this
# session the mount and the document-media socket it serves, and this starts no daemon of its
# own: two mounts of one workspace at one path cannot both stand. A session started from a
# build under test that no machine serves for serves its own, because the mount underneath
# belongs to the image and its wire is an older one; and a session with none shows the
# computer's own Home in Files instead of the workspace.
machine_files=0
if [[ ${TILO_SESSION_MACHINE_FILES:-} == 1 && -n ${TILO_FS_BLOB_SOCKET:-} \
      && -z "$(compgen -G "$TILO_IDENTITY_ROOT/device/certs/*.bin")" ]]; then
    # No person is founded here yet: the session founds them as it starts, and the machine's
    # daemon presents their identity, so it starts only after this session has. Waiting for it
    # here would wait for the session itself: the session is handed the machine's workspace, as
    # a device's first sign-in is, and reads it once the daemon serves it.
    machine_files=1
elif [[ ${TILO_SESSION_MACHINE_FILES:-} == 1 && -n ${TILO_FS_BLOB_SOCKET:-} ]]; then
    # The daemon is the machine's and starts beside this session, after the person's identity
    # is minted: wait for the socket it serves and the mount it publishes, as a login waits for
    # its unit. A machine that never serves them leaves this session its own to start.
    deadline=$((SECONDS + 180))
    while [[ ! -S $TILO_FS_BLOB_SOCKET ]]; do
        if [[ -s /run/tilo/fs.failed ]]; then
            say "the machine's files workspace did not start ($(< /run/tilo/fs.failed)); this session serves its own"
            break
        fi
        if ((SECONDS >= deadline)); then
            say "the machine did not serve $TILO_FS_BLOB_SOCKET; this session serves its own workspace"
            break
        fi
        sleep 0.2
    done
    if [[ -S $TILO_FS_BLOB_SOCKET ]]; then
        deadline=$((SECONDS + 60))
        while ! mountpoint -q "${TILO_WORKSPACE_ROOTS:-/var/workspace}" 2>/dev/null; do
            ((SECONDS < deadline)) || break
            sleep 0.1
        done
        if mountpoint -q "${TILO_WORKSPACE_ROOTS:-/var/workspace}" 2>/dev/null; then
            machine_files=1
        else
            say "the machine served $TILO_FS_BLOB_SOCKET but mounted no workspace; this session serves its own"
        fi
    fi
fi
if ((machine_files)); then
    # What Files reads, as a device's login gives it: the mount, the document media the daemon
    # serves, and the daemon's main pid, which the session records as it records the login's
    # unit so the daemon's connections are admitted to the workspace it mounts.
    export TILO_WORKSPACE_ROOTS=${TILO_WORKSPACE_ROOTS:-/var/workspace}
    export TILO_FS_BLOB_SOCKET
    if [[ -r /run/tilo/fs.pid ]]; then
        export TILO_FILES_ENDPOINT_PID=$(< /run/tilo/fs.pid)
    fi
    say "the machine serves the session's workspace at $TILO_WORKSPACE_ROOTS"
else
    files_state=$XDG_STATE_HOME/tilo/files
    files_runtime=$runtime/tilo/files-workspace
    mkdir -p "$files_state/mount" "$files_state/cache" "$files_runtime" "$runtime/tilo/files-storage"
    chmod 700 "$files_runtime" "$runtime/tilo/files-storage"
    # The workspace mounts where the system says a workspace mounts (/var/workspace,
    # tilo_paths::WORKSPACE_MOUNT) whenever this session may mount there: the session's own
    # grants and the sandbox each app is given are written in that path's terms, so only a mount
    # at that path is the workspace to the apps. A session that may not mount there keeps its
    # own folder and says so: its apps then see no workspace.
    files_mount=$files_state/mount
    if [[ $(id -u) == 0 ]] || [[ -w /var/workspace ]]; then
        mkdir -p /var/workspace 2>/dev/null || true
    fi
    if [[ -d /var/workspace ]] && { [[ $(id -u) == 0 ]] || [[ -w /var/workspace ]]; } \
        && ! mountpoint -q /var/workspace 2>/dev/null; then
        files_mount=/var/workspace
        chmod 700 "$files_mount" 2>/dev/null || true
    fi
    say "the session's workspace mounts at $files_mount"
    # This build's daemon, mounting this session's workspace with the capability list a device's
    # `fs.service` starts with: the shipped one, which grants the local person the whole workspace,
    # until the session tells the daemon its own and the daemon keeps that one here instead. The
    # workspace's file keys are given only as that list allows. Its authority and content sockets live in /run/tilo on a Tilo machine, which the image's tmpfiles
    # make; a desktop that is not Tilo has none, so they go in a private directory of this user's
    # whose path any socket fits (a socket path over 107 bytes is refused).
    if [[ ! -d /run/tilo ]] || [[ ! -w /run/tilo ]]; then
        export TILO_AUTHORITY_SOCKET_DIR=/tmp/tilo-files-$(id -u)
        mkdir -p -m 700 "$TILO_AUTHORITY_SOCKET_DIR"
    fi
    # One person's session: the mount is theirs alone, as the process harness takes it, so no
    # desktop's /etc/fuse.conf has to allow other users in.
    files_acl=$files_state/fs-capabilities.json
    [[ -f $files_acl ]] || cp "$repo_root/os/usr/share/tilo/fs-capabilities.json" "$files_acl"
    start_files() {
        # A daemon stopped to run a new build leaves its mount and sockets behind.
        if [[ -n ${started_us:-} ]]; then
            umount -l "$files_mount" 2>/dev/null || fusermount3 -uz "$files_mount" 2>/dev/null || true
            rm -f "$runtime/tilo/files-storage/storage.sock" "$files_runtime/fs-blobs.sock"
        fi
        TILO_FS_FUSE_OWNER_ONLY=1 setsid "$bin/fs" serve --mount-point "$files_mount" --cache-dir "$files_state/cache" \
            --storage-sock "$runtime/tilo/files-storage/storage.sock" \
            --blob-sock "$files_runtime/fs-blobs.sock" \
            --acl "$files_acl" --member person:local \
            --backend fuse >> "$logs/files-workspace.log" 2>&1 &
        files_pid=$!
        started_group=$files_pid
        # Files reads the workspace where the mount is (`TILO_WORKSPACE_ROOTS`, as a device's
        # login gives it), keeps document media at this session's socket, and records the daemon
        # as its endpoint, as it records the login's unit.
        if wait_for_socket "$files_runtime/fs-blobs.sock" "$files_pid"; then
            export TILO_WORKSPACE_ROOTS=$files_mount
            export TILO_FS_BLOB_SOCKET=$files_runtime/fs-blobs.sock
            export TILO_FILES_ENDPOINT_PID=$files_pid
        else
            # Why, in the session's own output: a failure nobody can read is a failure
            # nobody can fix, and this one runs inside a machine that keeps its logs.
            say "the session's files workspace did not start: Files shows the computer's Home (see $logs/files-workspace.log)"
            sed 's/^/    fs: /' "$logs/files-workspace.log" >&2 2>/dev/null || true
        fi
    }
    program_start[fs]=start_files
    : > "$logs/files-workspace.log"
    start_program fs
fi

# The person's cloud account folders are one mount per enabled cloud storage account under
# ~/Remote, the account socket Settings lists and syncs them on, and the file socket Files
# browses and imports through. The session starts that service itself, as it does on a Tilo
# device, and hands its connection to the person's own API: `$bin/fs` beside the session's own
# image is the one it starts.

cat >&2 <<EOF
    drive it:  XDG_RUNTIME_DIR=$runtime TILO_TEST_CONTROL=$control $bin/tilo-control $( ((headless)) && echo 'snapshot /tmp/shot.png' || echo windows)
EOF
start_shell() {
    env "${display_env[@]}" TILO_TEST_CONTROL="$control" setsid "$session_bus" "$dbus_daemon" \
        "${host_client[@]}" "$bin/tilo-session" "${backend[@]}" --test-control "$control" "${session_args[@]}" >> "$logs/session.log" 2>&1 &
    session_pid=$!
    started_group=$session_pid
    # Restarted alone, the session is back once it answers again, as at its first start.
    [[ -z ${started_us:-} ]] && return 0
    until session_answers "$state/session-restart.png"; do
        kill -0 "$session_pid" 2>/dev/null || return 1
        sleep 0.1
    done
    rm -f "$state/session-restart.png"
}
program_start[tilo-session]=start_shell
start_program tilo-session

# Whether the session answers on its control socket: with a frame of its own
# desktop where its backend reads frames back (headless), which is the first
# point its loop and the desktop it drew are up; a window's frames go to the
# host desktop alone, so a nested session answers with its windows instead.
session_answers() {
    if ((headless)); then
        TILO_TEST_CONTROL=$control "$bin/tilo-control" snapshot "$1" >/dev/null 2>&1
    else
        TILO_TEST_CONTROL=$control "$bin/tilo-control" windows >/dev/null 2>&1
    fi
}
# Where this session is, for tools that attach to it by its runtime directory
# or control socket (`tilolang dev --session`): the same JSON as --ready. The store is the
# device's, where a tool installs a build's app and finds the runtime it pins.
jq -n --arg control "$control" --arg runtime "$runtime" --arg state "$state" --arg bin "$bin" \
    --arg store "$app_store" --argjson pid "$$" \
    '{control: $control, runtime: $runtime, state: $state, bin: $bin, store: $store, pid: $pid}' \
    > "$runtime/session.json"
[[ -n $ready_out ]] && rm -f "$ready_out"
# Once the session answers, tell whoever drives it (--ready), and say which
# piece of its desktop it could not start: the session logs the surface it
# went without, and a desktop without one is a broken session.
confirm_ready() {
    local shot=$state/session-ready.png line
    until session_answers "$shot"; do
        kill -0 "$session_pid" 2>/dev/null || return 1
        sleep 0.2
    done
    rm -f "$shot"
    if [[ -n $ready_out ]]; then
        cp "$runtime/session.json" "$ready_out.partial"
        mv "$ready_out.partial" "$ready_out"
    fi
    local now=${EPOCHREALTIME/[.,]/}
    echo "the session answers after $(((now - started_us) / 1000)) ms"
    while IFS= read -r line; do
        say "!! this session started without part of its desktop: $line"
    done < <(grep -E 'no quick settings app is installed|no on-screen keyboard is installed|no lock screen' \
                 "$logs/session.log" 2>/dev/null || true)
}
started_us=${EPOCHREALTIME/[.,]/}
confirm_ready > "$logs/ready.log" &
# Until the session ends; a swap's signal restarts the program it names and the wait goes on, on
# the session's new process when the program was the session itself.
status=0
while :; do
    if ((restart_requested)); then
        restart_requested=0
        restart_program
        continue
    fi
    status=0
    wait "$session_pid" || status=$?
    ((restart_requested)) || break
done
# A session that ended before it ever answered said why in its log (a flag it refused, an
# identity that did not verify): its own last line goes to the terminal too, not only the log.
if ((status)) && ! grep -q '^the session answers' "$logs/ready.log" 2>/dev/null; then
    { grep -a '^tilo-session: ' "$logs/session.log" || true; } | tail -n 1 >&2
fi
exit "$status"
