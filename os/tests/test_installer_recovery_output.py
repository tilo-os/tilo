"""Run the production enrollment blocks with no device tools on PATH."""
from pathlib import Path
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
announce() { :; }
die() { log "error: $*" >&2; exit 1; }
install() { :; }
shred() { rm -f -- "$2"; }
unmount_installed_image() { :; }
sudo() { shift; "$@"; }
find() { :; }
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
  [[ $1 != teardown ]] || exit 0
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
  [[ $1 == server && $2 == keep-recovery-key && $(cat "$3") == "$VALUE" ]] || exit 98
  [[ -O $3 && $(stat -c %a "$3") == 600 ]] || exit 97
  echo delivered >> calls
  echo "$VALUE" >&2
  [[ $CASE != vault ]] || return 53
}
TILO_INSTALL_SIZES=$PWD/sizes
printf 'TILO_ESP_BYTES=0\nTILO_BOOT_BYTES=0\n' > sizes
DISK_ENCRYPT=helper ENC_DISK_ENCRYPT=helper TILO_BIN=vault
ENC_LUKS=fictional ENC_KEYFILE=sizes ENC_KEY=sizes ENC_STORE_PART='' MNT=fictional
ENCRYPT=1 WANT_FIDO2=1 WANT_PIN=0 OUTDIR=$PWD ALONGSIDE=0 GUIDED_ALONGSIDE=0
ENC_CLEANUP_TARGET=fictional
'''


def block(script, start, end):
    i = script.index(start)
    return script[i:script.index(end, i)]


class RecoveryOutput(unittest.TestCase):
    def exercise(self, route, case, expected):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for tool in ('awk', 'cat', 'rm', 'mktemp', 'ln', 'stat', 'sed', 'tail'):
                (root / tool).symlink_to('/usr/bin/' + tool)
            if case == 'occupied':
                (root / 'sentinel').write_text('untouched')
                (root / 'recovery-key.txt').symlink_to(root / 'sentinel')
            script = FAKES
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
                script += block(INSTALL, '  if [ -n "${PLAN_RECOVERY_KEY_FILE:-}" ]; then', '  for part in device-private')
                if case == 'after_delivery':
                    script += '[[ -z $PLAN_RECOVERY_KEY_FILE ]] && ! compgen -G "recovery-key.*" || exit 96\n'
                    script += 'die_status 46 "fictional finalization failure"\n'
                script += block(INSTALL, '# Only the interactive owner', 'exit 0')
                script = script.replace('/run/tilo-install', tmp)
            result = subprocess.run(['/usr/bin/bash', '-c', script], cwd=root, capture_output=True,
                text=True, env=dict(PATH=tmp, TMPDIR=tmp, HOME=tmp, CASE=case, VALUE=VALUE,
                                    INSTALL_PLAN=str(int(route == 'plan')),
                                    HELPER=str(OS / 'usr/libexec/tilo-disk-encrypt')))
            self.assertEqual(result.returncode, expected, (route, case))
            output = result.stdout + result.stderr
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
            calls = root / 'calls'
            if route == 'plan' and case in ('success', 'vault', 'after_delivery'):
                self.assertEqual(calls.read_text(), 'delivered\n')
            else:
                self.assertFalse(calls.exists())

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
                cases.update(vault=53, after_delivery=46)
            for case, status in cases.items():
                with self.subTest(route=route, case=case):
                    self.exercise(route, case, status)


if __name__ == '__main__':
    unittest.main()
