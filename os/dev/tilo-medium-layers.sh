#!/bin/bash
# Apply the prebuilt layers a development live medium was staged with to its own root,
# before the installer's services start.
#
# The live medium is a Tilo machine beside the one it installs: the installer runs its
# daemon, its command line, its sign-in and its install helpers. The Imager stages those
# components' layers at /etc/tilo/medium-layers when it stages a plan onto the medium
# (apps/imager's staging helper), so a rebuilt program reaches the medium through the same
# layer path an installed system takes, with no new base medium.
#
# Only a medium that trusts development signatures applies anything: the installer medium
# installs keys/cosign-dev.pub for a development channel target alone, and this unit is
# enabled in that same build (os/dev/build-custom-installer.sh), never on a release medium.
# The staged directory stays as the Imager left it; the layers are applied from a copy, since
# the device's own step removes each layer it applied.
set -euo pipefail

# The paths this runs on, and the tests rewrite.
dev_key=/usr/share/tilo/cosign-dev.pub
staged_top_root=/sysroot
staged_layers=/etc/tilo/medium-layers
incoming_parent=/var/lib/tilo-vm
incoming_name=medium-incoming
device_step=/usr/libexec/tilo/tilo-device-step

[[ -f $dev_key ]] \
  || { echo "tilo-medium-layers: the medium does not trust development signatures" >&2; exit 1; }

# The Imager stages at the top of the live root's partition. A live root booted from a
# composefs image runs a deployment under /state, whose /etc is not that top, so the top is
# /sysroot there.
top=""
if [[ -d $staged_top_root/composefs ]] && [[ -d $staged_top_root/etc/tilo ]]; then top=$staged_top_root; fi
staged="$top$staged_layers"
[[ -d $staged ]] || exit 0
[[ -n $(find "$staged" -mindepth 1 -maxdepth 1 -type f -print -quit) ]] || exit 0

incoming="$incoming_parent/$incoming_name"
rm -rf "$incoming"
install -d -m 0700 "$incoming"
chcon --reference=/var/lib "$incoming_parent" "$incoming" 2>/dev/null || true
for layer in "$staged"/*; do
  [[ -f $layer ]] || continue
  install -m 0600 "$layer" "$incoming/$(basename "$layer")"
  chcon --reference=/var/lib "$incoming/$(basename "$layer")" 2>/dev/null || true
done
"$device_step" apply-incoming --dir "$incoming"
# The step removes each pair it applied: anything left is a layer it refused, and the unit
# fails rather than run an installer that is not the build under test.
if [[ -n $(find "$incoming" -mindepth 1 -maxdepth 1 -print -quit) ]]; then
  echo "tilo-medium-layers: the medium kept layers it did not apply" >&2
  exit 1
fi
rmdir "$incoming"
