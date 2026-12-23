#!/usr/bin/env bash
# Every job owns its tap, trust decisions, app directory and Homebrew installation.
set -euo pipefail
mode=${1:?expected publish, formula, cask or rehearsal}
if [[ $EUID == 0 ]]; then
  # The Linux release VM starts as root. Never run Homebrew as root.
  exec setpriv --reuid=nobody --regid=nobody --clear-groups bash "$0" "$@"
fi
export -n HOMEBREW_TAP_TOKEN
work=$(mktemp -d /tmp/tilo-brew.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
export HOME="$work" TMPDIR="$work" XDG_CONFIG_HOME="$work/config"
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_ANALYTICS=1 HOMEBREW_NO_ENV_HINTS=1
export HOMEBREW_CACHE="$work/cache" HOMEBREW_LOGS="$work/logs"
git clone --quiet --depth 1 --branch 7.0.22 https://github.com/Homebrew/brew.git "$work/brew"
[[ $(git -C "$work/brew" rev-parse HEAD) == 32a8866f741cf6a8768c5ce368005f2c52a9b1f0 ]]
export PATH="$work/brew/bin:$PATH"
case "$mode" in
  rehearsal)
    TILO_TEST_REAL_BREW=1 python3 -m unittest tools.tests.test_imager_homebrew
    exit ;;
  publish)
    export GITHUB_REF_NAME="${T_REF#tag:}"
    mkdir "$work/assets"
    base="${TILO_RELEASE_SERVER%/}/$TILO_RELEASE_REPOSITORY/releases/download/$GITHUB_REF_NAME"
    for name in tilo-imager-linux-{x86_64,aarch64}.tar.gz tilo-imager-macos-{x86_64,aarch64}.dmg; do
      curl --fail --location --retry 3 --output "$work/assets/$name" "$base/$name"
    done
    export HOMEBREW_TAP_TOKEN
    bash apps/imager/packaging/publish-homebrew-tap.sh "$work/assets"
    exit ;;
  formula) ;;
  cask)
    case "$2" in
      aarch64) cpu=arm64 ;;
      x86_64) cpu=x86_64
        [[ $(arch -x86_64 /bin/sh -c 'sysctl -n sysctl.proc_translated') == 1 ]] ||
          { echo 'Intel cask requires Rosetta' >&2; exit 1; } ;;
      *) exit 2 ;;
    esac
    brew() { arch "-$cpu" /bin/bash "$work/brew/bin/brew" "$@"; } ;;
  *) exit 2 ;;
esac

tap=$TILO_HOMEBREW_TAP_NAME
package=$tap/tilo-imager
brew tap "$tap" "${TILO_RELEASE_SERVER%/}/$TILO_HOMEBREW_TAP_REPOSITORY.git"
brew trust "--$mode" "$package"
if [[ $mode == formula ]]; then
  brew install --formula "$package"
  brew test "$package"
  brew uninstall --formula "$package"
else
  mkdir "$work/Applications"
  app="$work/Applications/Tilo Imager.app"
  brew install --cask --appdir="$work/Applications" "$package"
  brew list --cask tilo-imager >/dev/null
  actual=$(lipo -archs "$app/Contents/MacOS/tilo-imager-bin")
  [[ $actual == "$cpu" ]] || { echo "Expected $cpu cask, got $actual" >&2; exit 1; }
  version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
  [[ $T_REF == "tag:imager-v$version" ]] || { echo "Unexpected version $version" >&2; exit 1; }
  brew uninstall --cask tilo-imager
  [[ ! -e "$app" ]]
fi
