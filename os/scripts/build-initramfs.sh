#!/bin/bash
# Build the image's initramfs for KVER and check what dracut put in it.
#
#   build-initramfs.sh KVER
#
# TILO_INITRAMFS_MODULES overrides the dracut modules the initramfs must
# contain; its default is the desktop's set, and a headless image names the ones
# it has, which drops the greeter and the splash from both the build and its
# checks.
#
# Used by the rootfs build and by the dev image's board layer, so a board dev
# image boots from the same initramfs recipe as the released image.
#
# --add rather than trusting the base's drop-ins to pull these in: the same
# invocation produced an initramfs WITH the crypt modules locally and WITHOUT
# them under the CI builder, silently, and a missing module here is a root
# that cannot be unlocked. Naming them makes dracut fail instead of omit.
# Tilo installs only onto a local block device and supports passphrase,
# TPM2, FIDO2 and sibling unlock. The last one is part of the tilo-rollback
# module, which carries the image's NetworkManager to reach the owner's other
# devices, but starts it only for a root whose LUKS2 header enrolled that
# factor; it parses no network-root command line and pulls in no network-root
# module. Network roots and network-bound disk encryption
# add DHCP/TLS/NFS/iSCSI parsers plus startup work to every signed UKI with
# no supported way to use them. The supported roots are Btrfs and Ext4;
# Ext4 must be available before pivot_root for an Ext4 installation. Keep
# XFS as a signed rescue/secondary-filesystem module after pivot_root.
# Omit the consumers as well as their parents: bootc explicitly adds
# clevis-pin-tpm2, and dracut can auto-select the other Clevis pins and
# network-root transports. Omitting only clevis/network leaves their
# dependencies unsatisfied. Local TPM unlock uses systemd-cryptsetup and
# tpm2-tss; local NVMe does not require the nvmf network-root module.
# The native GPU drivers whose firmware dominates the image (nouveau's GSP
# firmware alone is ~100 MB) stay out of every profile's initramfs: the
# built-in simpledrm draws plymouth and the passcode prompt, and the native
# driver loads from the root after switch-root. This keeps the UKI small
# enough to load and unpack quickly and to fit several generations on the ESP.
set -euo pipefail
kver="${1:?usage: build-initramfs.sh KVER}"

# A filesystem the rescue path needs is either a module this kernel carries or
# built into it: the custom Tilo kernel builds both as modules, the base kernel a
# headless image boots may have them built in, and the initramfs is complete
# either way.
filesystem_present() {
  local name="$1"
  if find "/usr/lib/modules/$kver" -type f -path "*/fs/$name/$name.ko*" -print -quit | grep -q .; then
    return 0
  fi
  grep -qx "kernel/fs/$name/$name.ko" "/usr/lib/modules/$kver/modules.builtin" 2>/dev/null
}
filesystem_present ext4 || { echo 'signed Ext4 rescue module is missing' >&2; exit 1; }
filesystem_present xfs || { echo 'signed XFS rescue module is missing' >&2; exit 1; }
# ldconfig -r in dracut requires absolute include patterns. Fedora's
# default relative pattern resolves to the same directory without -r.
sed -i 's@^include ld\.so\.conf\.d/\*\.conf$@include /etc/ld.so.conf.d/*.conf@' /etc/ld.so.conf
# Build containers do not guarantee a writable /dev/log. Keep -v stderr
# diagnostics while disabling the distro's default syslog sink.
printf 'sysloglvl=0\n' > /etc/dracut.conf.d/99-tilo-build-logging.conf
omit_modules="network network-legacy network-manager nfs iscsi nvmf nbd fcoe fcoe-uefi nbde clevis clevis-pin-null clevis-pin-sss clevis-pin-tang clevis-pin-tpm2 crypt-ssh"
required_modules="crypt systemd-cryptsetup tpm2-tss plymouth tilo-rollback tilo-greeter"
add_modules="$required_modules"
log="$(mktemp /tmp/tilo-dracut.XXXXXX)"
trap 'rm -f -- "$log"' EXIT
if [ -z "${TILO_INITRAMFS_MODULES:-}" ]; then
  # The desktop image: it signs in before the root is open, so the initramfs
  # carries the greeter and the splash.
  dracut --force --reproducible --compress zstd -v --kver "$kver" \
      --omit "network network-legacy network-manager nfs iscsi nvmf nbd fcoe fcoe-uefi nbde clevis clevis-pin-null clevis-pin-sss clevis-pin-tang clevis-pin-tpm2 crypt-ssh" \
      --omit-drivers "amdgpu nouveau xe xfs" \
      --add-drivers ext4 \
      --add "crypt systemd-cryptsetup tpm2-tss plymouth tilo-rollback tilo-greeter" \
      "/usr/lib/modules/$kver/initramfs.img" > "$log" 2>&1 \
    || { cat "$log" >&2; exit 1; }
else
  # A headless image (the server OS) names the modules it has. It has no
  # greeter and draws no splash, so those are omitted along with everything the
  # desktop omits; the same checks below still hold it to what it asked for.
  required_modules="$TILO_INITRAMFS_MODULES"
  add_modules="$TILO_INITRAMFS_MODULES"
  for optional in plymouth tilo-greeter; do
    case " $required_modules " in
      *" $optional "*) ;;
      *) omit_modules="$omit_modules $optional" ;;
    esac
  done
  dracut --force --reproducible --compress zstd -v --kver "$kver" \
      --omit "$omit_modules" \
      --omit-drivers "amdgpu nouveau xe xfs" \
      --add-drivers ext4 \
      --add "$add_modules" \
      "/usr/lib/modules/$kver/initramfs.img" > "$log" 2>&1 \
    || { cat "$log" >&2; exit 1; }
fi
test -s "/usr/lib/modules/$kver/initramfs.img"
# Record what dracut says it included, and check THAT rather than reading the
# image back. dracut wraps the contents in a squashfs, and listing one needs
# privileges an unprivileged image builder does not have — so inspecting the
# artefact reports "no cryptsetup" for an initramfs that has it. dracut's own
# report is the same fact without the privilege dependency, and shipping the
# list lets the runtime check use it too.
mkdir -p /usr/lib/tilo
sed -n 's/.*Including module: \([a-z0-9_-]*\).*/\1/p' "$log" \
  | sort -u > /usr/lib/tilo/initramfs-modules.txt
# Record every kernel module that actually landed in initramfs.img via lsinitrd
# so both the build check below and downstream image checks verify real drivers.
lsinitrd "/usr/lib/modules/$kver/initramfs.img" \
  | sed -n 's|.*/\([A-Za-z0-9_-]*\)\.ko\(\.[a-z0-9]*\)\{0,1\}$|\1|p' \
  | sort -u > /usr/lib/tilo/initramfs-drivers.txt
printf '%s\n' amdgpu nouveau xe xfs > /usr/lib/tilo/initramfs-omitted-drivers.txt
for m in $required_modules; do
  grep -qx "$m" /usr/lib/tilo/initramfs-modules.txt || {
    echo "dracut did not include the $m module; an encrypted root could not be opened" >&2
    cat /usr/lib/tilo/initramfs-modules.txt >&2; exit 1; }
done
for m in $omit_modules; do
  ! grep -qx "$m" /usr/lib/tilo/initramfs-modules.txt || {
    echo "unsupported initramfs module $m was included" >&2; exit 1; }
done
# When sibling unlock is in the initramfs, every core bare-metal and VM
# Ethernet driver present in this kernel must be included (or built in) so a
# headless server can reach the owner's devices before its root is open.
if grep -qx tilo-rollback /usr/lib/tilo/initramfs-modules.txt; then
  for drv in e1000e igb igc r8169 virtio_net; do
    if find "/usr/lib/modules/$kver" -type f -name "${drv}.ko*" -print -quit | grep -q .; then
      grep -qx "$drv" /usr/lib/tilo/initramfs-drivers.txt || {
        echo "dracut omitted Ethernet driver $drv from the initramfs; bare-metal sibling unlock would have no NIC" >&2
        exit 1
      }
    fi
  done
fi
echo "build-initramfs: built /usr/lib/modules/$kver/initramfs.img ($(stat -c '%s' "/usr/lib/modules/$kver/initramfs.img") bytes)"
# The greeter is the initramfs's largest part: its build, faces, keymaps,
# voices and sound stack, measured by its module as it installs them. They
# grow only on purpose: raise the budget with the change that needs it.
# Measured at 64,188,287 bytes on x86_64 (aarch64's build is smaller) with the greeter
# linked with fat LTO and one codegen unit; aborting on a panic (profile `initrd`,
# Cargo.toml) took 6 MB more off its binary since. A greeter linked with the release
# build's thin LTO and parallel codegen adds 76.7 MB, so os/image/compile.sh links it
# as its profile says. One linked without LTO (TILO_GREETER_BUDGET=report,
# os/Containerfile) adds about 80.8 MB: its size is reported, not held to the budget.
# The touch screen drivers with input drivers of their own and virtio input added
# 0.56 MB; with them the x86_64 greeter added 65,013,902 bytes.
case " $required_modules " in
*" tilo-greeter "*)
greeter_budget=65600000
greeter_bytes="$(sed -n 's/.*tilo-greeter: the greeter adds \([0-9]*\) bytes.*/\1/p' "$log")"
[ -n "$greeter_bytes" ] || {
  echo "dracut did not report what the greeter adds to the initramfs" >&2; exit 1; }
if [ "$greeter_bytes" -gt "$greeter_budget" ]; then
  echo "the greeter adds $greeter_bytes bytes to the initramfs, over its budget of $greeter_budget" >&2
  if [ "${TILO_GREETER_BUDGET:-enforce}" = report ]; then
    echo "(reported only: this greeter was linked without LTO, which releases always use)" >&2
  else
    exit 1
  fi
fi
;;
esac
# A board image (one with a hardware-profile definition) also reads its
# initramfs back: the profile's firmware and boot modules, and the Wi-Fi pieces
# sibling unlock installs only optionally. Generic images skip this.
python3 -B "$(dirname "${BASH_SOURCE[0]}")/verify-board-initramfs.py" "$kver"
