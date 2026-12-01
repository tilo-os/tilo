#!/usr/bin/env bash
# Assert that the preinstalled application store can actually be built and
# will actually work.
#
#   ./os/tests/app_store.sh
#
# Three things here have no knowledge of each other and every one of them
# fails silently — as an empty launcher, or as an app that installs fine and
# then refuses to start:
#
#   * Every apps/<name>/tilo-app.toml declares `runtime = "tilo-runtime/<release>"`.
#     The image bakes one build of that release, from RUNTIME_RELEASE in
#     os/Containerfile, named `<release>+native.<abi digest>`, and pack-apps.sh
#     stamps that id into every packaged app. Were the release and the bake
#     different, every packaged app would be refused.
#   * os/Containerfile derives the app package list from the `apps/…` entries
#     in the workspace members, and cargo takes *package* names there. A
#     directory whose package name differs would be silently absent from the
#     build, and its app silently absent from the image.
#   * os/scripts/pack-apps.sh finds each binary by the basename of the
#     manifest's `[entrypoint].bin`. A manifest naming a binary no crate
#     produces packs nothing.
#
# Exit codes: 0 all assertions hold; 1 at least one failed.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
CONTAINERFILE="$REPO/os/Containerfile"
# The compile, outside any image build: what the image packs, and with which features.
COMPILE="$REPO/os/image/compile.sh"
# shellcheck source=lib/containerfile.sh
. "$REPO/os/tests/lib/containerfile.sh"
PACK="$REPO/os/scripts/pack-apps.sh"

fail=0
ok()  { printf 'ok    %s\n' "$*"; }
bad() { printf 'FAIL  %s\n' "$*" >&2; fail=1; }

for f in "$CONTAINERFILE" "$PACK" "$REPO/Cargo.toml"; do
  [ -r "$f" ] || { bad "missing $f"; exit 1; }
done

# The native apps under apps/: every app the image ships may be a tilolang package
# (apps/tl), and then the checks of a native app's manifest and crate below hold for none.
shopt -s nullglob
manifests=("$REPO"/apps/*/tilo-app.toml)
shopt -u nullglob

if [ "${#manifests[@]}" -eq 0 ]; then
  ok "no native app under apps/: every app the image packs is a tilolang package"
else
# --- 1. the baked runtime version is the one the apps ask for ----------------
baked="$(sed -n 's/^ARG RUNTIME_RELEASE=\(.*\)$/\1/p' "$CONTAINERFILE" | head -1)"
if [ -z "$baked" ]; then
  bad "could not read ARG RUNTIME_RELEASE — the declaration it is parsed out of moved"
else
  declared="$(sed -n 's/^runtime  *= *"tilo-runtime\/\([^"]*\)".*/\1/p' "${manifests[@]}" \
                | sort -u)"
  count="$(printf '%s\n' "$declared" | grep -c . || true)"
  if [ "$count" -ne 1 ]; then
    bad "apps declare $count different runtime versions, so no single bake can serve them:
      $(printf '%s' "$declared" | tr '\n' ' ')"
  elif [ "$declared" = "$baked" ]; then
    ok "runtime bundle bakes $baked, which is what every app manifest declares"
  else
    bad "os/Containerfile bakes tilo-runtime/$baked but the apps declare tilo-runtime/$declared
      The launcher looks for /usr/lib/tilo-runtime/$declared/ and will refuse every
      preinstalled app with RuntimeBundleMissing. Change ARG RUNTIME_RELEASE in
      os/Containerfile, or the manifests, so the two agree."
  fi
fi

# --- 2. every app is a workspace member with a unique Cargo package name -----
missing_member=0
bad_name=0
declare -A app_package_names=()
for m in "${manifests[@]}"; do
  dir="$(dirname "$m")"
  rel="apps/$(basename "$dir")"
  grep -qF "\"$rel\"" "$REPO/Cargo.toml" || { bad "$rel is not a workspace member"; missing_member=1; }
  # build-thin-apps.sh reads this package name from Cargo.toml. It deliberately
  # need not equal the directory (an app's package may avoid the
  # registry's `windows` package making `cargo -p windows` ambiguous).
  pkg="$(sed -n 's/^name = "\(.*\)"/\1/p' "$dir/Cargo.toml" | head -1)"
  if [ -z "$pkg" ] || [ -n "${app_package_names[$pkg]:-}" ]; then
    bad "$rel has an empty or duplicate app package name '$pkg'"
    bad_name=1
  else
    app_package_names[$pkg]="$rel"
  fi
done
[ "$missing_member" = 1 ] || ok "all ${#manifests[@]} app manifests sit in workspace members"
[ "$bad_name" = 1 ] || ok "every app package name is present and unique, so -p resolves"

# --- 3. every manifest entrypoint names a binary some crate produces ---------
no_bin=0
for m in "${manifests[@]}"; do
  dir="$(dirname "$m")"
  rel="apps/$(basename "$dir")"
  entry="$(sed -n 's/^bin  *= *"\([^"]*\)".*/\1/p' "$m" | head -1)"
  if [ -z "$entry" ]; then
    bad "$rel: no [entrypoint].bin — pack-apps.sh cannot place a payload binary"
    no_bin=1
    continue
  fi
  want="$(basename "$entry")"
  # Either an explicit [[bin]] name, or the package name as the default bin.
  have="$(sed -n '/^\[\[bin\]\]/,/^$/s/^name = "\(.*\)"/\1/p' "$dir/Cargo.toml")"
  [ -n "$have" ] || have="$(sed -n 's/^name = "\(.*\)"/\1/p' "$dir/Cargo.toml" | head -1)"
  grep -qx "$want" <<<"$have" || {
    bad "$rel: manifest entrypoint is '$entry' but the crate builds [$(printf '%s' "$have" | tr '\n' ' ')]"
    no_bin=1
  }
done
[ "$no_bin" = 1 ] || ok "every manifest entrypoint names a binary its crate builds"

# Thin tapp binaries must all opt into the same shared-runtime edge. Merely
# building runtime-dylib is not enough: one forgotten app silently returns to a
# 20–30 MB static archive, and building apps separately creates incompatible
# Rust crate hashes even when every individual link succeeds.
thin_bad=0
for m in "${manifests[@]}"; do
  dir="$(dirname "$m")"
  grep -Eq '^thin = \[[^]]*"dep:runtime-dylib"' "$dir/Cargo.toml" \
    || { bad "$(basename "$dir") does not define the shared-runtime thin feature"; thin_bad=1; }
  grep -q '^runtime-dylib = .*optional = true' "$dir/Cargo.toml" \
    || { bad "$(basename "$dir") does not make runtime-dylib an optional dependency"; thin_bad=1; }
done
[ "$thin_bad" = 1 ] || ok "all ${#manifests[@]} apps opt into one ABI-matched shared runtime"
fi

# Cargo may compile two instances of the same dependency when their feature
# sets differ across a Rust dylib boundary. That links, but the mangled crate
# hashes differ and the loader later reports undefined symbols. Keep the
# runtime UI feature set at the collection-wide superset and require a loader
# smoke test before a bundle can be signed.
#
# Every target section that names the toolkit must carry the superset: a
# section that asks for less builds an instance the apps' never meet.
runtime_manifest="$REPO/crates/sdk/runtime-dylib/Cargo.toml"
thin_builder="$REPO/os/scripts/build-thin-apps.sh"
ui_lines=$(grep -cE '^ui = \{ package = "tilo-ui"' "$runtime_manifest")
webview_lines=$(grep -cE '^tilo-ui-webview = ' "$runtime_manifest")
superset=1
[ "$ui_lines" -gt 0 ] && [ "$webview_lines" -gt 0 ] || superset=0
while IFS= read -r line; do
  for feature in portal dmabuf-import gpu-video mpris model; do
    case "$line" in
      *"\"$feature\""*) ;;
      *) superset=0 ;;
    esac
  done
done < <(grep -E '^ui = \{ package = "tilo-ui"' "$runtime_manifest")
while IFS= read -r line; do
  case "$line" in
    *'"webview-adblock"'*) ;;
    *) superset=0 ;;
  esac
done < <(grep -E '^tilo-ui-webview = ' "$runtime_manifest")
if [ "$superset" = 1 ] \
   && grep -Fq 'thin app/runtime ABI mismatch' "$thin_builder" \
   && grep -Fq 'symbol lookup error|undefined symbol|error while loading shared libraries' "$thin_builder"; then
  ok "thin apps and the shared runtime enforce one loadable UI ABI"
else
  bad "thin app packaging can still sign a runtime/app pair with incompatible Rust crate hashes"
fi

SIZE_POLICY="$REPO/crates/core/tilo-app-package/max-app-bytes"
policy_bytes=$(cat "$SIZE_POLICY")
if grep -q 'crates/core/tilo-app-package/max-app-bytes' "$PACK" \
   && ! grep -Eq 'POLICY_MAX_TAPP_BYTES=[0-9]' "$PACK" \
   && ! grep -q 'RECOVERY_MAX_TAPP_BYTES' "$PACK" \
   && grep -q 'include_str!("../max-app-bytes")' \
        "$REPO/crates/core/tilo-app-package/src/lib.rs"; then
  ok "pack-apps enforces the canonical tapp ceiling shared with the Rust checks, without app exceptions"
else
  bad "pack-apps does not enforce the canonical tapp ceiling from the shared policy file"
fi

weakening_output=$(MAX_TAPP_BYTES=$((policy_bytes + 1)) "$PACK" 2>&1)
weakening_status=$?
if [ "$weakening_status" -ne 0 ] \
   && grep -q "cannot exceed the $policy_bytes-byte application policy" <<<"$weakening_output"; then
  ok "pack-apps refuses an environment override that weakens the size policy"
else
  bad "MAX_TAPP_BYTES can weaken the canonical application size policy"
fi

# Each app is held to its own budget (tools/perf/tapp-size-budget) when it is
# packed, not only to the format ceiling: an app that grew is named with its
# size and budget, instead of a whole layer failing later as "over 8 MB".
budget_probe=$(
  msg() { printf '%s\n' "$*" >&2; }
  die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
  BUDGET_DIR="$REPO/tools/perf/tapp-size-budget" TAPP_ARCH=aarch64 TAPP_BUDGET=enforce
  eval "$(sed -n '/^app_budget() {/,/^for t in "\$PKG_BIN"/p' "$PACK" | sed '$d')"
  budget=$(app_budget so.tilo.settings aarch64)
  [ -n "$budget" ] || exit 1
  check_budget "settings (so.tilo.settings)" so.tilo.settings "$budget" || exit 1
  if refusal=$(check_budget "settings (so.tilo.settings)" so.tilo.settings "$((budget + 1))"); then exit 1; fi
  printf '%s\n' "$refusal"
)
if [ -n "$budget_probe" ] \
   && grep -q "so.tilo.settings" <<<"$budget_probe" \
   && grep -q "over its aarch64 budget of" <<<"$budget_probe" \
   && grep -q 'check_budget "\$app (\$id)"' "$PACK" \
   && grep -q 'COPY tools/perf/tapp-size-budget /build/tools/perf/tapp-size-budget' "$CONTAINERFILE"; then
  ok "pack-apps refuses an app over its own size budget and names the app, its size and its budget"
else
  bad "pack-apps does not hold each app to its budget in tools/perf/tapp-size-budget"
fi

# The dependencies are the collector's closure: DT_NEEDED and the libraries the
# runtime loads on first use (GLib, GStreamer; #4020).
if grep -q -- '--include /out/libruntime_dylib.so' "$CONTAINERFILE" \
   && grep -q 'tilo-collect-runtime-dependencies.py' "$CONTAINERFILE" \
   && grep -q -- '--library-dir /out /out/libruntime_dylib.so' "$CONTAINERFILE"; then
  ok "the signed runtime bundle carries the shared runtime and its ELF dependencies"
else
  bad "the image builds thin apps but does not bundle their shared runtime dependencies"
fi

# --- 4. the store the builder writes is the store the image ships ------------
# pack-apps.sh writes registry.toml with absolute payload paths, so the path it
# installs to has to be the path the rootfs stage copies to, byte for byte.
store="$(sed -n 's/^STORE="\${STORE:-\(.*\)}"$/\1/p' "$PACK" | head -1)"
if [ -z "$store" ]; then
  bad "could not read the default STORE out of os/scripts/pack-apps.sh"
elif containerfile_has_copy "$CONTAINERFILE" "$store/" "$store/" apps-payload; then
  ok "the image copies the app store from and to $store, so registry paths resolve"
else
  bad "os/Containerfile does not copy $store/ to $store/
      pack-apps.sh records absolute payload paths; copying the store anywhere
      else leaves every registry row pointing at a directory that is not there."
fi

# --- 5. the launcher actually reads that store -------------------------------
reg="$REPO/crates/core/package-store/src/layout.rs"
if [ ! -r "$reg" ]; then
  bad "missing $reg"
elif grep -q "SYSTEM_DATA_DIR: &str = \"$store\"" "$reg"; then
  ok "the package store's system store constant is $store"
else
  bad "$reg does not point SYSTEM_DATA_DIR at $store — the image would ship a
      store nothing reads."
fi

# --- 6. the runtime bundle is baked where app looks for it ------------
# pack-apps.sh installs each package with `app install`, and that refuses
# any package whose declared runtime is absent (satisfy_runtime ->
# RuntimeDependencyMissing). It only ever consults two directories: the per-user
# one, which does not exist in a container build, and the system one from
# runtime_bundle::system_bundle_path. So the bake has to land on the system path
# during the *builder* stage — not merely be copied there afterwards, which is a
# stage too late and left all 46 packages refused at install time.
#
# Checked against the constant rather than against a repeated literal, so moving
# system_bundle_path fails here instead of at the next image build. The check
# itself lives in the package store's installer, which app runs:
# satisfy_runtime asks runtime_status, bundle_status asks runtime_present, and
# runtime_present asks runtime_bundle_present, which has to look on the system
# path.
BUNDLE_LIB="$REPO/crates/core/runtime-bundle/src/lib.rs"
INSTALLER="$REPO/crates/core/package-store/src/installer/mod.rs"
sysroot="$(sed -n 's|^ *PathBuf::from("\(/usr/lib/tilo-runtime\)").join(version)$|\1|p' \
             "$BUNDLE_LIB" | head -1)"
if [ ! -r "$BUNDLE_LIB" ] || [ ! -r "$INSTALLER" ]; then
  bad "missing $BUNDLE_LIB or $INSTALLER — cannot check where the bundle is looked up"
elif [ -z "$sysroot" ]; then
  bad "could not read the system bundle root out of runtime_bundle::system_bundle_path
      ($BUNDLE_LIB) — the declaration it is parsed out of moved, so this check
      cannot see its subject and must not pass."
else
  status="$(sed -n '/^fn bundle_status(/,/^}/p' "$INSTALLER")"
  carrier="$(sed -n '/^fn runtime_present(/,/^}/p' "$INSTALLER")"
  present="$(sed -n '/^pub fn runtime_bundle_present(/,/^}/p' "$INSTALLER")"
  satisfy="$(sed -n '/^fn satisfy_runtime(/,/^}/p' "$INSTALLER")"
  # The roots the installer looks for a runtime's build in: the device's store, then the image's.
  roots="$(sed -n '/^pub fn bundle_roots(/,/^}/p' "$BUNDLE_LIB")"
  if { printf '%s' "$present" | grep -q 'system_bundle_path' \
       || { printf '%s' "$present" | grep -q 'bundle_roots()' \
            && printf '%s' "$roots" | grep -q 'system_bundle_path'; }; } \
     && printf '%s' "$carrier" | grep -q 'runtime_bundle_present' \
     && printf '%s' "$status" | grep -q 'runtime_present' \
     && printf '%s' "$satisfy" | grep -q 'runtime_status'; then
    ok "app resolves a declared runtime against $sysroot"
  else
    bad "$INSTALLER's install-time runtime check (satisfy_runtime) no longer consults system_bundle_path, so baking into
        $sysroot would no longer satisfy the install-time runtime check."
  fi
  if grep -q -- "--out-root $sysroot " "$CONTAINERFILE" \
     && grep -q -- '--release "${RUNTIME_RELEASE}"' "$CONTAINERFILE" \
     && grep -q 'RUNTIME_ID="tilo-runtime/$(cat /out/runtime-version)"' "$CONTAINERFILE"; then
    ok "os/Containerfile bakes the runtime build into $sysroot and stamps it into every app"
  else
    bad "os/Containerfile does not bake the ABI-named runtime build into $sysroot, or does
      not stamp its id into the packed apps
      app looks there and nowhere else that exists during a container
      build, so every packaged app is refused at install time with
      RuntimeDependencyMissing and the image never builds."
  fi
  # The runtime reaches the rootfs through runtime-image-payload, which copies
  # the builder's tree to /image$sysroot (beside the font catalog's hard links,
  # #4003); the rootfs copies that /image/usr/ to /usr/ whole.
  if containerfile_has_copy "$CONTAINERFILE" "/image/usr/" "/usr/" runtime-image-payload \
     && grep -q -- "--mount=type=bind,from=apps-payload,source=$sysroot,target=/tilo-runtime,ro" "$CONTAINERFILE" \
     && grep -q -- "cp -a /tilo-runtime /image$sysroot " "$CONTAINERFILE"; then
    ok "the image copies the runtime bundle from and to $sysroot"
  else
    bad "os/Containerfile does not copy $sysroot/ to $sysroot/ — the booted system
      would have no bundle at the path the launcher resolves, and every app would
      fail at launch with RuntimeBundleMissing."
  fi
fi

# --- 7. every REQUIRED sandbox service has something serving it --------------
# `[sandbox.services]` entries marked `required@<v>` are hard launch
# dependencies: resolve_service_binds returns RequiredMissing when
# $XDG_RUNTIME_DIR/tilo/services/<name>.sock is absent, so the app does not
# start at all. An optional one only warns. Shipping an app whose required
# service has no supervisor in the image is therefore shipping an app that
# cannot run — which is how the Terminal came to declare `ush = "required@1"`
# while nothing built, installed or started a `ush`.
#
# The convention this asserts: a required service `<name>` is served by
# /usr/lib/systemd/user/tilo-<name>.service, enabled directly or through a
# shipped socket activation unit, whose ExecStart
# runs a binary the image installs on the socket the launcher looks at.
required=""
[ "${#manifests[@]}" -eq 0 ] || required="$(grep -h '^[a-z_-]* *= *"required@' "${manifests[@]}" \
              | sed 's/^\([a-z_-]*\) *=.*/\1/' | sort -u)"
if [ -z "$required" ]; then
  ok "no app declares a required sandbox service"
else
  for svc in $required; do
    unit_name=$svc
    unit_rel="os/usr/lib/systemd/user/tilo-$unit_name.service"
    unit="$REPO/$unit_rel"
    users="$(grep -l "^$svc *= *\"required@" "${manifests[@]}" \
               | sed 's|.*/apps/\([^/]*\)/.*|\1|' | tr '\n' ' ')"
    # Collaboration is session state owned by the desktop, not an
    # independent daemon. Starting a second broker would race the desktop
    # for the same socket and split apps across two CRDT sessions. Prove the
    # image ships the owner and that it binds the launcher's canonical path.
    if [ "$svc" = "collab" ]; then
      # Which file of the session defines the app wire, and which one starts it,
      # is the session's own business, and both have moved before. What has to
      # hold is that exactly one file of the crate defines it, that this file
      # binds the launcher's socket, and that another file of the crate calls
      # it.
      session_src="$REPO/crates/desktop/session/src"
      native="$(grep -rlF 'pub(crate) fn start_app_wire(' "$session_src" || true)"
      defined="$(printf '%s\n' "$native" | grep -c . || true)"
      if [ "$defined" -ne 1 ]; then
        bad "apps [$users] require 'collab', but $defined files of the session define start_app_wire, where exactly one must: the app wire that serves it is gone, renamed or split."
      else
        callers="$(grep -rlF 'start_app_wire(' "$session_src" | grep -vxF "$native" || true)"
        if grep -Fq 'launcher::services::collab_socket()' "$native" && [ -n "$callers" ]; then
          ok "the session starts 'collab' on the launcher's canonical service socket"
        else
          bad "apps [$users] require 'collab', but the session does not visibly serve its app wire on launcher::services::collab_socket(): ${native#"$REPO"/} defines it."
        fi
      fi
      containerfile_installs_output "$CONTAINERFILE" tilo-session /usr/bin/tilo-session \
        && ok "the image installs the session that owns 'collab'" \
        || bad "os/Containerfile does not install /usr/bin/tilo-session, so the session-owned 'collab' app wire cannot start."
      continue
    fi
    # 'tools' stays optional for the four apps that declare it, and nothing in
    # the image binds its socket yet: typed tool launches wait for the desktop
    # to serve them again.
    # The system interface is no daemon either: it is the launcher's
    # image-owned system authority grant, served to the image's control panel
    # when it declares it, at a version the image declares serving.
    if [ "$svc" = "system" ]; then
      services="$REPO/crates/core/launcher/src/services.rs"
      authority="$REPO/crates/core/launcher/src/system_authority.rs"
      if grep -Fq 'pub const SYSTEM_SERVICE: &str = "system";' "$services" \
          && grep -Fq 'services.contains_key(crate::services::SYSTEM_SERVICE)' "$authority" \
          && grep -Eq '^system *= *[0-9]+' "$REPO/os/usr/share/tilo/system-interfaces.toml" \
          && containerfile_copy_contract "$CONTAINERFILE" | \
             awk -F '\t' '$3 == "/usr/share/tilo/system-interfaces.toml" { found=1 } END { exit !found }'; then
        ok "apps [$users] require 'system': the launcher grants it and the image declares serving it"
      else
        bad "apps [$users] require 'system', but the launcher's grant or the image's system-interfaces.toml does not serve it."
      fi
      continue
    fi
    if [ ! -r "$unit" ]; then
      bad "apps [$users] declare '$svc' as a required service, but $unit_rel does not exist.
      The launcher refuses to start those apps when
      \$XDG_RUNTIME_DIR/tilo/services/$svc.sock is absent, so they would be
      shipped unable to launch."
      continue
    fi
    socket_rel="os/usr/lib/systemd/user/tilo-$unit_name.socket"
    socket="$REPO/$socket_rel"
    if grep -q "systemctl --global enable tilo-$unit_name.service" "$CONTAINERFILE"; then
      ok "tilo-$unit_name.service is globally enabled, so '$svc' is served for every session"
    elif [ -r "$socket" ] \
        && grep -q "systemctl --global enable tilo-$unit_name.socket" "$CONTAINERFILE" \
        && containerfile_has_copy "$CONTAINERFILE" "$socket_rel" "/usr/lib/systemd/user/tilo-$unit_name.socket" \
        && grep -Fxq "ListenStream=%t/tilo/services/$svc.sock" "$socket" \
        && grep -Fxq "Service=tilo-$unit_name.service" "$socket" \
        && grep -Eq '^WantedBy=.+\.target$' "$socket"; then
      ok "tilo-$unit_name.socket is installed and globally enabled on the canonical '$svc' socket"
    else
      bad "$unit_rel has neither a globally enabled service nor an installed, enabled
      activation socket serving '$svc' and activating tilo-$unit_name.service."
    fi
    grep -q "ExecStart=.*%t/tilo/services/$svc\.sock" "$unit" \
      && ok "tilo-$unit_name.service serves the socket path the launcher resolves" \
      || bad "$unit_rel does not serve %t/tilo/services/$svc.sock, which is where
      launcher::services::socket_for('$svc') looks."
    svc_bin="$(sed -n 's|^ExecStart=\([^ ]*\).*|\1|p' "$unit" | head -1)"
    if [ -z "$svc_bin" ]; then
      bad "$unit_rel has no ExecStart, so nothing checks that its binary ships"
    elif containerfile_copy_contract "$CONTAINERFILE" | \
         awk -F '\t' -v d="$svc_bin" '($1 == "builder" || $1 == "components.toml") && $3 == d { found=1 } END { exit !found }'; then
      ok "the image installs $svc_bin for '$svc'"
    else
      bad "os/Containerfile never copies $svc_bin into the image, so
      tilo-$unit_name.service would fail at every start and apps [$users] could not launch."
    fi
  done
fi

# Thin apps must use the same package set as CI's default collection: a
# divergent graph made image thin apps ~1.9 MB of .text larger than
# package-apps (#1158).
if grep -Fq 'if [ "${TILO_WITH_BROWSER}" = "0" ]; then THIN_EXCLUDES="browser"; else THIN_EXCLUDES=""; fi' "$COMPILE" \
   && ! grep -Eq '^exclude *=.*"browser"' "$REPO/dist/apps/app-collections.toml"; then
  ok "image thin apps carry the Browser like the default collection, unless the image omits it"
else
  bad "the image thin-app package set diverges from the default collection's Browser
      (it may leave the Browser out only when TILO_WITH_BROWSER=0 omits its engine)"
fi

# --- an image build proves its daemon and session are release builds ---------
# A development daemon lists its own device key beside the system's app
# publishers, which is the state the system Settings' grant rests on. pack-apps.sh
# refuses a daemon or session whose `--version` reports developer environment
# overrides open, but only an image build that names the release binaries can be
# refused: TILO_IMAGE_BUILD=1 requires RELEASE_BIN_DIR, and the compile puts both
# binaries in /out. A recipe that forgets it fails at the packing; this says so
# before the image build.
no_release_bins=0
for recipe in "$REPO/os/Containerfile" "$REPO/os/Containerfile.hosted-guest" \
              "$REPO/os/image/helpers/apps-payload.Containerfile"; do
  [ -f "$recipe" ] || continue
  grep -q 'os/scripts/pack-apps.sh' "$recipe" || continue
  grep -q 'TILO_IMAGE_BUILD=1' "$recipe" || continue
  if ! grep -q 'RELEASE_BIN_DIR=/out' "$recipe"; then
    bad "$(realpath --relative-to="$REPO" "$recipe") packs an image without RELEASE_BIN_DIR=/out,
      so nothing proves the daemon and session it ships honour no developer
      environment overrides (os/scripts/pack-apps.sh)"
    no_release_bins=1
  fi
done
[ "$no_release_bins" = 1 ] \
  || ok "every image recipe packing apps names the release binaries its packing proves"

# --- nobody may re-enable ashpd's default backend ----------------------------
# ashpd refuses to compile with both of its runtime backends on:
#   compile_error!("You can't enable both async-std & tokio features at once")
# Its own default is async-std; the workspace pins it to
# `default-features = false, features = ["tokio"]` so the whole graph agrees on
# one runtime. A member that says `default-features = true` does not get a
# private async-std copy — cargo unions features, so it turns ashpd off for
# every portal-using crate at once.
#
# A crate whose ashpd sits behind a feature that is off by default does this
# invisibly: no ordinary build, no --shots run and no CI job compiles it. The
# OS image is the first thing that asks for the feature, so the image build is
# where it surfaces — after the cold Rust compile. A grep costs nothing and
# catches it before the build starts.
offenders="$(grep -rln 'ashpd *= *{[^}]*default-features *= *true' \
               --include=Cargo.toml "$REPO" 2>/dev/null \
             | grep -v '/vendor/' | sed "s|^$REPO/||" | tr '\n' ' ')"
if [ -z "$offenders" ]; then
  ok "no crate re-enables ashpd's default (async-std) backend over the workspace pin"
else
  bad "these crates ask for ashpd with default-features = true: $offenders
      ashpd's default is async-std and the workspace pins tokio. Cargo unions
      features, so this does not stay local — ashpd then has both backends and
      refuses to compile at all, for every crate that uses a portal."
fi

exit "$fail"
