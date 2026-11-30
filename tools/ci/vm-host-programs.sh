#!/usr/bin/env bash
# The programs of the host's own Tilo, installed where the session user runs them: tilo-vm and
# the daemon and CLI it was built with (tilo-vm-binary-x86_64), and a person's session and the
# control client its own shell is driven by (session-host), with the fonts the session sets its
# text in beside it (font-seed). That session is a test-support build, whose text system is the
# canonical fixture and verifies the whole `fixtures` catalog, so that scope is staged: the
# product's lacks a face the fixture names, and the session aborts at its first frame. The daemon
# starts the person's shell from beside itself, so the session goes where tilo-runtime is. Run as
# root, before tools/ci/vm-host-person.sh.
set -euo pipefail
vm=/target/tilo-vm-bin
session=/target/session-pieces/host
seed=/target/font-seed
bin=/usr/local/bin
[[ -x $vm/tilo-vm ]] || { echo "no $vm/tilo-vm: the check needs tilo-vm-binary-x86_64" >&2; exit 1; }
[[ -x $session/tilo-session ]] || { echo "no $session/tilo-session: the check needs session-host" >&2; exit 1; }
[[ -d $seed ]] || { echo "no $seed: the check needs font-seed" >&2; exit 1; }
install -m 0755 -t "$bin" "$vm/tilo-vm" "$vm/tilo" "$vm/tilo-runtime" \
  "$session/tilo-session" "$session/tilo-control"
TILO_FONT_IMAGE_SEED=$seed TILO_FONT_ASSETS_OFFLINE=1 \
  python3 -I tools/font-catalog.py prepare crates/ui/ui-core/assets/fonts "$bin/fonts" --scope fixtures >/dev/null
