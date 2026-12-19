"""Run the production enrollment blocks with no device tools on PATH."""
from pathlib import Path
import os
import shutil
import signal
import subprocess
import tempfile
import unittest

OS = Path(__file__).resolve().parents[1]
INSTALL = (OS / 'usr/libexec/tilo-install').read_text()
IMAGE = (OS / 'dev/disk-image.sh').read_text()
VALUE = 'fictional-orchard-recovery'
MARKER = '::tilo-recovery-key::'
FAKES = r'''
set -euo pipefail
log() { printf '%s\n' "$*"; }
msg() { log "$@"; }
step() { log "$@"; }
phase() { :; }
announce() { echo "$*" >> diagnostics; }
die() { log "error: $*" >&2; exit 1; }
install() { :; }
shred() { echo clear >> events; rm -f -- "$2"; }
unmount_installed_image() { echo unmount >> events; [[ $CASE != busy ]]; }
restore_firmware_boot_state() { echo restore >> events; }
remove_guided_partitions() { echo rollback >> events; }
sudo() { shift; "$@"; }
find() { :; }
# Darwin's link(1) takes an exact destination like GNU ln -T.
if [[ $OSTYPE == darwin* ]]; then
  ln() { [[ $# == 4 && $1 == -T && $2 == -- ]] && /bin/link "$3" "$4"; }
fi
printf() {
  if [[ $CASE == partial && ${2:-} == "$VALUE" ]]; then
    builtin printf '%s' "${VALUE:0:10}"
    return 42
  fi
  builtin printf "$@"
}
systemd-cryptenroll() {
  case " $* " in
    *' --recovery-key '*)
      echo "$VALUE"
      if [[ $CASE == ambiguous ]]; then echo "$VALUE"; fi
      if [[ $CASE == early ]]; then echo "$VALUE" >&2; return 32; fi ;;
    *' --fido2-device=auto '*) [[ $CASE != late ]] || { echo "$VALUE" >&2; return 34; } ;;
    *) exit 99 ;;
  esac
}
cryptsetup() { [[ $1 == open && $CASE != verify ]] || { echo "$VALUE"; return 33; }; }
qrencode() { echo fictional-qr; }
helper() (
  if [[ -n ${TILO_IDENTITY_ROOT:-} ]]; then
    [[ -z $PLAN_RECOVERY_KEY_FILE ]] && ! compgen -G "recovery-key.*" || exit 96
    echo unlock >> events
    exit 0
  fi
  if [[ $1 == teardown ]]; then
    echo teardown >> events
    [[ $CASE != close_failed ]] || exit 58
    # Run the public helper with inert operations and independent readback.
    umount() { [[ $CASE != held_boot || $1 != */boot ]]; }
    cryptsetup() {
      if [[ $1 == luksUUID ]]; then echo fictional; else [[ $CASE != held ]]; fi
    }
    findmnt() {
      [[ $CASE == incomplete ]] || echo /
      if [[ $CASE == held_boot ]]; then echo "$ENC_MNT/boot"; fi
      [[ $CASE != mounts_unknown ]]
    }
    lsblk() {
      if [[ $* == *NAME,TYPE* ]]; then echo 'fictional disk'; return; fi
      echo 'part '
      if [[ $CASE == held ]]; then echo 'crypt '; fi
      [[ $CASE != devices_unknown && $CASE != TERM_uncertain ]]
    }
    source "$HELPER" "$@"
    exit $?
  fi
  if [[ $1 == finish ]]; then
    echo finish >> events
    [[ $CASE != after_delivery ]] || { echo "error: fictional finalization failure" >&2; exit 46; }
    exit 0
  fi
  case $CASE in
    noisy|duplicate|missing|empty)
      echo "       $VALUE" >&2
      echo fictional-qr
      [[ $CASE == missing ]] || echo "::tilo-recovery-key::$VALUE"
      [[ $CASE != empty ]] || echo '::tilo-recovery-key::'
      [[ $CASE != duplicate ]] || echo "::tilo-recovery-key::$VALUE" >&2
      [[ $CASE != noisy ]] || exit 47
      exit 0 ;;
    joined) echo "::tilo-recovery-key::${VALUE}::tilo-recovery-key::$VALUE"; exit 0 ;;
    spaced) echo "::tilo-recovery-key::$VALUE other"; exit 0 ;;
    partial) echo "::tilo-recovery-key::$VALUE"; exit 0 ;;
  esac
  source "$HELPER" "$@"
)
vault() {
  if [[ $1 == login ]]; then
    echo joined >> events
    return 0
  fi
  [[ $1 == server && $2 == keep-recovery-key && $(cat "$3") == "$VALUE" ]] || exit 98
  [[ -O $3 && $(stat "${mode[@]}" "$3") == 600 ]] || exit 97
  echo attempt >> events
  echo "$VALUE"
  echo "$VALUE" >&2
  case $CASE in
    vault|busy|close_failed|held|held_boot|mounts_unknown|devices_unknown|incomplete) return 53 ;;
    TERM_uncertain) kill -s TERM "$BASHPID" ;;
    TERM|HUP|INT) kill -s "$CASE" "$BASHPID" ;;
  esac
  echo accepted >> events
  [[ $CASE != lost_ack ]] || return 54
}
TILO_INSTALL_SIZES=$PWD/sizes
printf 'TILO_ESP_BYTES=0\nTILO_BOOT_BYTES=0\n' > sizes
DISK_ENCRYPT=helper ENC_DISK_ENCRYPT=helper TILO_BIN=vault
ENC_LUKS=fictional ENC_KEYFILE=sizes ENC_KEY=sizes ENC_STORE_PART='' MNT=fictional
ENCRYPT=1 WANT_FIDO2=1 WANT_PIN=0 OUTDIR=$PWD ALONGSIDE=0 GUIDED_ALONGSIDE=0
ENC_CLEANUP_TARGET=fictional
'''

# Exercise the actual plan from joining through finalization.
# Keep the surrounding service, identity and storage operations inert.
PLAN = r'''
ALONGSIDE=1 GUIDED_ALONGSIDE=1 SERVER_DESTINATION=1 UNLOCK_MODE=owner-device PLAN_NETWORK_NAME=''
DEPLOY_ETC=$PWD STAGED_TICKET=$PWD/ticket HOSTNAME_VAL=fictional ENC_MNT=$PWD
mode=(-c %a)
if [[ $OSTYPE == darwin* ]]; then mode=(-f %Lp); fi
find_installed_var() { echo "$PWD/target"; }
systemctl() {
  if [[ $1 == stop && $CASE == cancelled_after_ack ]]; then kill -s TERM "$BASHPID"; fi
}
apply_plan_network() { :; }
label_installed_tilo_path() { :; }
getent() { :; }
installed_daemon_owner() { echo fictional; }
chown() { :; }
chmod() { :; }
cp() { :; }
sync() { :; }
'''


def block(script, start, end):
    i = script.index(start)
    return script[i:script.index(end, i)]


class RecoveryOutput(unittest.TestCase):
    def exercise(self, route, case, expected):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for tool in ('awk', 'cat', 'rm', 'mktemp', 'ln', 'stat', 'sed', 'tail'):
                (root / tool).symlink_to(shutil.which(tool, path=os.defpath))
            if case == 'occupied':
                (root / 'sentinel').write_text('untouched')
                (root / 'recovery-key.txt').symlink_to(root / 'sentinel')
            script = FAKES
            if route == 'plan':
                (root / 'recovery-key').write_text('preexisting')
                (root / 'ticket').write_text('fictional')
                (root / 'vault').symlink_to('/usr/bin/false')
                for directory in ('tilo', 'live/device-private', 'live/device', 'live/state'):
                    (root / directory).mkdir(parents=True)
                script += PLAN
            elif route == 'interactive':
                # Prepared partitions are never disposable on failure.
                script += 'ALONGSIDE=1\n'
            if route == 'direct':
                script += 'source "$HELPER" enrol fictional --key-file sizes --fido2\n'
            elif route == 'image':
                script += block(IMAGE, 'RECOVERY_FILE=""', "# --- bib's customizations.user")
                if case == 'interrupted':
                    script += 'echo "error: fictional conversion failure" >&2; exit 45\n'
                script += block(IMAGE, '# Publish only after', 'msg "DONE:')
            else:
                script += block(INSTALL, 'die_status() {', '# The shared immutable-image')
                script += block(INSTALL, '  PLAN_RECOVERY_KEY_FILE=""', '  [ -n "$ENC_MNT" ]')
                script += block(INSTALL, '# --- 2b. multi-factor', 'udevadm settle')
                if case == 'interrupted':
                    script += 'die_status 45 "fictional configuration failure"\n'
                if route == 'plan':
                    plan = block(INSTALL, '# The login a planned machine makes',
                                 '# Only after every step above succeeded')
                    script += plan.replace('live=/var/lib/tilo', 'live="$PWD/live"')
                script += block(INSTALL, '# Only the interactive owner', 'exit 0')
                script = script.replace('/run/tilo-install', tmp)
            result = subprocess.run([shutil.which('bash'), '-c', script], cwd=root, capture_output=True,
                start_new_session=True, timeout=15,
                text=True, env=dict(PATH=tmp, TMPDIR=tmp, HOME=tmp, CASE=case, VALUE=VALUE,
                                    INSTALL_PLAN=str(int(route == 'plan')),
                                    HELPER=str(OS / 'usr/libexec/tilo-disk-encrypt')))
            self.assertEqual(result.returncode, expected, (route, case))
            output = result.stdout + result.stderr
            diagnostics = root / 'diagnostics'
            if diagnostics.exists():
                self.assertNotIn(VALUE[:10], diagnostics.read_text())
                self.assertNotIn(MARKER, diagnostics.read_text())
                output += diagnostics.read_text()
            if expected and case != 'occupied':
                self.assertIn('error:', output)
            self.assertNotIn(VALUE[:10], result.stderr)
            if route in ('direct', 'interactive') and not expected:
                self.assertEqual(result.stdout.count(VALUE), 1)
                self.assertEqual(result.stdout.splitlines()[-1], MARKER + VALUE)
            else:
                self.assertNotIn(VALUE[:10], output)
                self.assertNotIn(MARKER, output)
            self.assertNotIn('fictional-qr', output)
            if route != 'image':
                self.assertFalse(list(root.glob('recovery-key.*')))
            self.assertFalse((root / '.enrol.log').exists())
            self.assertFalse(list(root.glob('tmp.*')))
            owner = root / 'recovery-key.txt'
            self.assertFalse(list(root.glob('.recovery.*')))
            if case == 'occupied':
                self.assertEqual((root / 'sentinel').read_text(), 'untouched')
            elif route == 'image' and not expected:
                self.assertEqual(owner.read_text(), VALUE + '\n')
                self.assertEqual(owner.stat().st_mode & 0o777, 0o600)
                self.assertEqual(owner.stat().st_uid, root.stat().st_uid)
            else:
                self.assertFalse(owner.exists())
            events = root / 'events'
            if route == 'plan':
                self.assertEqual((root / 'recovery-key').read_text(), 'preexisting')
                accepted = case in ('success', 'lost_ack', 'after_delivery', 'cancelled_after_ack')
                blocked = case in ('busy', 'close_failed', 'held', 'held_boot',
                                    'mounts_unknown', 'devices_unknown', 'incomplete', 'TERM_uncertain')
                attempted = accepted or blocked or case in ('vault', 'TERM', 'HUP', 'INT')
                order = ['joined', 'attempt'] if attempted else []
                if accepted:
                    order.append('accepted')
                if attempted or case in ('partial', 'interrupted'):
                    order.append('clear')
                if accepted and case != 'lost_ack':
                    order.append('unlock')
                if case in ('success', 'after_delivery'):
                    order.append('finish')
                order.append('unmount')
                if case != 'busy':
                    order.append('teardown')
                order.append('restore')
                if expected and not blocked:
                    order.append('rollback')
                self.assertEqual(events.read_text().splitlines(), order)
            elif route == 'interactive':
                self.assertEqual(events.read_text().splitlines(), ['unmount', 'teardown', 'restore'])
            else:
                self.assertFalse(events.exists())

    def test_failed_store_setup_keeps_output_private(self):
        store = (OS / 'tests/store_volume.sh').read_text()
        script = 'set -uo pipefail\nfail=0\n' + block(store, 'bad() {', 'exactly_once()')
        script += r"""
encryptor=fake luks_part=fake tmp=fake store_part=fake store_key=fake
run_root() {
  echo '::tilo-recovery-key::fictional-store-output'
  echo 'fictional-private-diagnostic' >&2
  return "$STATUS"
}
"""
        script += block(store, '  if store_stdout=', '  deploy_etc=')
        script += 'exit "$fail"\n'
        for status in (37, 143):
            with self.subTest(status=status):
                result = subprocess.run(['/bin/bash', '-c', script], text=True, capture_output=True,
                                        env=dict(PATH='/nonexistent', STATUS=str(status)))
                self.assertEqual(result.returncode, 1)
                self.assertEqual(result.stdout, '')
                self.assertEqual(result.stderr, f'FAIL  enrol with a store volume failed (exit {status})\n')

    def test_planned_recovery(self):
        # Background runners can leave SIGINT ignored across exec. Bash cannot
        # trap a signal ignored at startup, even in a new session. A caught
        # signal returns to its default disposition when the child execs.
        if signal.getsignal(signal.SIGINT) == signal.SIG_IGN:
            previous = signal.signal(signal.SIGINT, signal.default_int_handler)
            self.addCleanup(signal.signal, signal.SIGINT, previous)
        cases = dict(success=0, vault=53, busy=53, close_failed=53, lost_ack=54,
                     held=53, held_boot=53, mounts_unknown=53, devices_unknown=53,
                     incomplete=53, TERM_uncertain=143,
                     TERM=143, HUP=129, INT=130, after_delivery=46, cancelled_after_ack=143)
        for case, status in cases.items():
            with self.subTest(case=case):
                self.exercise('plan', case, status)

    def test_failure_and_delivery(self):
        for route in ('direct', 'interactive', 'plan', 'image'):
            cases = dict(early=32, verify=33, ambiguous=1, success=0)
            if route != 'image':
                cases['late'] = 34
            if route != 'direct':
                cases.update(noisy=47, duplicate=1, missing=1, empty=1, spaced=1,
                             interrupted=45, joined=1)
            if route != 'interactive':
                cases['partial'] = 42
            if route == 'image':
                cases['occupied'] = 1
            if route == 'plan':
                del cases['success']  # Covered with the other vault outcomes above.
            for case, status in cases.items():
                with self.subTest(route=route, case=case):
                    self.exercise(route, case, status)


if __name__ == '__main__':
    unittest.main()
