#!/usr/bin/env bash
# The Android emulator a walk drives, in a podman container: the SDK's emulator, platform-tools
# and the android-35 google_apis x86_64 system image, rendering with SwiftShader, so a host needs
# KVM and no GPU.
#
#   tools/android-walk/emulator.sh image          # build the image, once (needs network)
#   tools/android-walk/emulator.sh start          # boot it, or say it is already up
#   tools/android-walk/emulator.sh install APK    # install the APK, replacing any earlier one
#   tools/android-walk/emulator.sh adb ARGS...    # adb against the emulator
#   tools/android-walk/emulator.sh log            # the app's logcat (`-d`, all of it)
#   tools/android-walk/emulator.sh stop           # kill the emulator and remove the container
#
# $WALK_EMU_IMAGE names the image (default localhost/tilo-android-walk) and $WALK_EMU_CPUS /
# $WALK_EMU_MEMORY its share of this host. The emulator reaches this host's loopback as
# 10.0.2.2, which is how the walk host (tools/android-walk/host.rs) is reached from it.
set -euo pipefail

image=${WALK_EMU_IMAGE:-localhost/tilo-android-walk}
container=${WALK_EMU_CONTAINER:-tilo-android-walk}
cpus=${WALK_EMU_CPUS:-6}
memory=${WALK_EMU_MEMORY:-8g}
base=${WALK_EMU_BASE:-registry.fedoraproject.org/fedora:44}
sdk=/opt/android-sdk
api=android-35
port=5560

die() { echo "android-walk: $*" >&2; exit 1; }

in_emulator() { # run a shell line inside the container
  podman exec "$container" bash -lc "$1"
}

adb_() {
  in_emulator "PATH=$sdk/platform-tools:\$PATH ANDROID_HOME=$sdk adb -s emulator-$port $*"
}

# The image: a Fedora with the emulator'"'"'s runtime libraries, a JDK for avdmanager, and the SDK'"'"'s
# emulator, platform-tools and system image.
image() {
  podman image exists "$image" && { echo "android-walk: $image is built"; return; }
  podman run --name "$container-sdk" --network host "$base" bash -lc "
    set -eux
    dnf install -y --setopt=install_weak_deps=False java-25-openjdk-headless unzip which \
      libX11 libxkbfile libXext libXdamage libXfixes libXcomposite libXcursor libXi libXrandr \
      libXrender libXtst libxcb libdrm mesa-libgbm nss nspr pulseaudio-libs libsecret libbsd \
      libuuid ncurses-libs libpng fontconfig freetype dbus-libs expat libxkbcommon \
      libxkbcommon-x11 xcb-util-wm xcb-util-image xcb-util-keysyms xcb-util-renderutil alsa-lib \
      libglvnd-egl libglvnd-glx procps-ng iproute util-linux
    dnf clean all
    mkdir -p $sdk/cmdline-tools
    curl -fsSL -o /tmp/cmdline-tools.zip https://dl.google.com/android/repository/commandlinetools-linux-13114758_latest.zip
    unzip -q /tmp/cmdline-tools.zip -d $sdk/cmdline-tools
    mv $sdk/cmdline-tools/cmdline-tools $sdk/cmdline-tools/latest
    rm /tmp/cmdline-tools.zip
    yes | $sdk/cmdline-tools/latest/bin/sdkmanager --sdk_root=$sdk --licenses >/dev/null
    $sdk/cmdline-tools/latest/bin/sdkmanager --sdk_root=$sdk emulator platform-tools \
      'system-images;$api;google_apis;x86_64'
  "
  podman commit "$container-sdk" "$image" >/dev/null
  podman rm "$container-sdk" >/dev/null
  echo "android-walk: $image is built"
}

start() {
  if podman container exists "$container"; then
    [ "$(podman inspect "$container" --format '{{.State.Running}}')" = true ] ||
      podman start "$container" >/dev/null
  else
    podman run -d --name "$container" --network host --device /dev/kvm \
      --cpus "$cpus" --memory "$memory" "$image" sleep infinity >/dev/null
  fi
  if adb_ devices 2>/dev/null | grep -q "emulator-$port[[:space:]]*device"; then
    echo "android-walk: the emulator is up"
    return
  fi
  # The AVD lives in the container: it is made once and reused until the container goes.
  in_emulator "
    set -e
    export ANDROID_HOME=$sdk ANDROID_SDK_ROOT=$sdk HOME=/root
    export ANDROID_USER_HOME=/avd ANDROID_AVD_HOME=/avd/avd ANDROID_EMULATOR_HOME=/avd
    export PATH=\$ANDROID_HOME/platform-tools:\$PATH
    mkdir -p \$ANDROID_AVD_HOME
    [ -d /avd/avd/walk.avd ] || echo no | $sdk/cmdline-tools/latest/bin/avdmanager -s \
      create avd --force -n walk -k 'system-images;$api;google_apis;x86_64' -d pixel_6
    nohup $sdk/emulator/emulator -avd walk -port $port -no-window -no-audio -no-boot-anim \
      -gpu swiftshader_indirect -no-snapshot -no-metrics >/avd/emulator.log 2>&1 &
  "
  echo "android-walk: waiting for the emulator"
  in_emulator "
    timeout 300 adb -s emulator-$port wait-for-device
    timeout 300 adb -s emulator-$port shell 'until [ \"\$(getprop sys.boot_completed)\" = 1 ]; do sleep 1; done'
  " || die "the emulator did not finish booting: see \`$0 adb shell getprop\` and the container's /avd/emulator.log"
  # A phone whose screen sleeps stops drawing, which a walk reads as a bug of the app's.
  adb_ shell settings put system screen_off_timeout 2147483647
  echo "android-walk: the emulator is up"
}

install() {
  local apk=${1:?the APK to install}
  start
  adb_ install -r -d "$apk"
}

case ${1:-} in
  image) shift; image "$@" ;;
  start) shift; start "$@" ;;
  install) shift; install "$@" ;;
  adb) shift; adb_ "$@" ;;
  log) shift; adb_ logcat -d -v brief "$@" | grep -E "/(tilo|DEBUG|libc) |FATAL|Fatal" || true ;;
  stop)
    adb_ emu kill >/dev/null 2>&1 || true
    podman rm -f "$container" >/dev/null 2>&1 || true
    echo "android-walk: stopped" ;;
  *) die "usage: $0 image|start|install APK|adb ARGS...|log|stop" ;;
esac
