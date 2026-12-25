#!/usr/bin/python3
"""Validate actual cycle option parsing and both VM boot argument paths."""
from pathlib import Path
import subprocess
import hashlib
import os
import re
import socket
import sys
import tempfile
import unittest

SCRIPT = (Path(__file__).resolve().parents[1] / 'dev/test-installer-cycle.sh').read_text()


class CycleGraphicsTests(unittest.TestCase):
    def test_repair_check_uses_the_admin_prompt_and_propagates_failure(self):
        console = Path(__file__).resolve().parents[1] / 'dev/serial-console.py'
        password = b"test only $pass'word"
        with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as listener:
            path = str(Path(tmp) / 'serial')
            listener.bind(path)
            listener.listen()
            listener.settimeout(5)
            with subprocess.Popen(
                [sys.executable, str(console), path, '--log', os.devnull, '--login-stdin', 'tester',
                 '--timeout', '3', '--deadline', '3', '--sudo', '--run', '/usr/libexec/tilo-recovery-boot-check'],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            ) as child:
                child.stdin.write(password)
                child.stdin.close()
                peer, _ = listener.accept()
                with peer:
                    peer.settimeout(5)

                    def entered():
                        line = bytearray()
                        while not line.endswith(b'\r'):
                            chunk = peer.recv(4096)
                            self.assertTrue(chunk, "console closed before return")
                            line.extend(chunk)
                        return bytes(line)

                    self.assertEqual(entered(), b'\r')
                    peer.sendall(b'\x1b[0m' * 20 + b'host login: ')
                    self.assertEqual(entered(), b'tester\r')
                    peer.sendall(b'Password: ')
                    self.assertEqual(entered(), password + b'\r')
                    peer.sendall(b'\r\n$ ')
                    command = entered()
                    self.assertNotIn(password, command)
                    peer.sendall(command + b'\r\n__TILO_RUN_BEGIN__\r\n__TILO_SUDO__')
                    self.assertEqual(entered(), password + b'\r')
                    peer.sendall(b'\r\nSOME CHECKS FAILED\r\n__TILO_RUN_END__1\r\n')
                    self.assertEqual(child.wait(timeout=5), 1)
                    self.assertEqual(child.stdout.read().strip(), b'SOME CHECKS FAILED')
                    self.assertNotIn(password, child.stderr.read())

    def test_shot_ocr_initializes_its_own_name_under_nounset(self):
        library = Path(__file__).resolve().parents[1] / 'dev/installer-cycle-lib.sh'
        with tempfile.TemporaryDirectory() as temporary:
            script = '''set -euo pipefail
source "$1"
run="$2"; out="$2"; vm=fixture
fixture() { printf frame > "$run/$2.png"; }
tesseract() { printf ready; }
shot_ocr fresh
'''
            result = subprocess.run(['bash', '-c', script, 'test', str(library), temporary],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), str(Path(temporary) / 'fresh.png'))
            self.assertEqual((Path(temporary) / 'fresh.txt').read_text(), 'ready')

    def test_unlock_requires_a_fresh_disk_prompt_and_types_once_over_stdin(self):
        library = Path(__file__).resolve().parents[1] / 'dev/installer-cycle-lib.sh'
        script = r'''
set -euo pipefail
source "$1"
run="$2"; out="$2"; vm=fixture
printf 'Unlock Tilo' > "$run/observe.ppm"
printf 'Unlock Tilo' > "$run/observe.png"
printf 'Unlock Tilo' > "$out/observe.txt"
fixture() {
  case "$1" in
    shot)
      n=$(($(cat "$run/count") + 1))
      echo "$n" > "$run/count"
      case "$n" in
        1) return 1 ;;
        2) return 0 ;;
        3) printf 'broken' ;;
        4) printf 'Choose a backup passphrase' ;;
        5|6) printf 'Unlock\nTilo' ;;
        7) printf 'Welcome back' ;;
        8) printf 'Cycle User  Password' ;;
      esac > "$run/$2.png" ;;
    status) echo running ;;
    console-port) if [ "$(cat "$run/count")" -lt 7 ]; then echo closed; else echo open; fi ;;
    greeter-ready)
      cat "$run/count" >> "$run/probes"
      test "$(cat "$run/count")" = 8 ;;
    type)
      test "$#" = 2 && test "$2" = - && test "$(cat)" = dummy-secret || return 1
      cat "$run/count" >> "$run/typed" ;;
    keys) test "$2" = ret ;;
  esac
}
tesseract() {
  if grep -q broken "$1"; then printf 'Unlock Tilo'; return 1; fi
  cat "$1"
}
sleep() { :; }
echo 0 > "$run/count"
unlock_target_to_greeter dummy-secret result
'''
        with tempfile.TemporaryDirectory() as temporary:
            result = subprocess.run(['bash', '-c', script, 'test', str(library), temporary],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((Path(temporary) / 'result.txt').read_text(), 'Cycle User  Password')
            self.assertEqual((Path(temporary) / 'typed').read_text().splitlines(), ['5'])
            self.assertEqual((Path(temporary) / 'probes').read_text().splitlines(), ['7', '8'])
            self.assertNotIn('dummy-secret', result.stderr + result.stdout)

    def test_reboot_only_types_into_the_installed_accounts_sign_in(self):
        dev = Path(__file__).resolve().parents[1] / 'dev'
        script = r'''
set -euo pipefail
dev_dir="$1"; run="$2"; out="$2"; vm=fixture; TILO_PASS=dummy-secret; TILO_USER=cycleuser
source "$dev_dir/installer-cycle-lib.sh"
target_reboot_started=$(date +%s)
die() { echo "$*" >&2; exit 1; }
sleep() { :; }
tesseract() { cat "$1"; }
fixture() {
  case "$1" in
    status) echo running ;;
    shot)
      n=$(($(cat "$run/count") + 1))
      echo "$n" > "$run/count"
      case "$n" in
        1) printf "Someone Else\nPassword\nCan't sign in" ;;
        2) printf "Cycle User\nPassword\nCan't sign in\nIncorrect password" ;;
        3) printf "Cycle User\nPassword" ;;
        4) printf "Cycle User\nPassword\nCan't sign in" ;;
        5) printf "Cycle User\notheruser\nPassword\nCan't sign in" ;;
        6) printf "Cycle User\ncycleuser\nPassword\nCan't sign in" ;;
        7)
          if [[ ${REJECT:-} == yes ]]; then
            printf "Cycle User\nPassword\nIncorrect password. Try again."
            return
          fi
          if [[ $PORT == open ]]; then echo 'Strip1'; else echo 'ShowingStrips CycleUser > Strip'; fi ;;
        *) return 1 ;;
      esac > "$run/$2.png" ;;
    console-port)
      test "$(cat "$run/count")" != 4 || return 1
      echo "$PORT" ;;
    greeter-ready) test "$PORT" = open && test "$(cat "$run/count")" = 6 ;;
    type)
      test "$2" = - && test "$(cat)" = "$TILO_PASS" || exit 91
      echo "type $(cat "$run/count")" >> "$run/events" ;;
    keys|login) echo "$* $(cat "$run/count")" >> "$run/events" ;;
  esac
}
echo 0 > "$run/count"
sign_in_after_reboot greeter desktop "$target_reboot_started"
'''
        for port, expected in [('closed', ['type 6', 'keys ret 6']),
                               ('open', ['login --passcode-only 6'])]:
            with self.subTest(port=port), tempfile.TemporaryDirectory() as temporary:
                result = subprocess.run(['bash', '-c', script, 'test', str(dev), temporary],
                                        env={**os.environ, 'PORT': port},
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((Path(temporary) / 'events').read_text().splitlines(), expected)
                self.assertNotIn('dummy-secret', result.stdout + result.stderr)

        with tempfile.TemporaryDirectory() as temporary:
            result = subprocess.run(['bash', '-c', script, 'test', str(dev), temporary],
                                    env={**os.environ, 'PORT': 'closed', 'REJECT': 'yes'},
                                    capture_output=True, text=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('rejected sign-in', result.stderr)
            evidence = Path(temporary)
            self.assertEqual((evidence / 'count').read_text().strip(), '7')
            self.assertEqual((evidence / 'events').read_text().splitlines(), ['type 6', 'keys ret 6'])
            self.assertTrue((evidence / 'desktop-signin-error.png').is_file())
            self.assertFalse((evidence / 'desktop-problem.txt').exists())

    def test_interrupted_setup_authenticates_before_resuming_identity_backup(self):
        library = Path(__file__).resolve().parents[1] / 'dev/installer-cycle-lib.sh'
        start = SCRIPT.index('unlock_target_to_greeter "$TILO_PASS" 09-')
        resume = SCRIPT[start:SCRIPT.index('complete_first_login 11', start)]
        script = r'''
set -euo pipefail
source "$1"
run="$2"; out="$2"; vm=fixture; export TILO_PASS=dummy-secret
die() { echo "$*" >&2; exit 1; }
sleep() { :; }
tesseract() { cat "$1"; }
fixture() {
  case "$1" in
    status) echo running ;;
    shot) cp "$run/display" "$run/$2.png" ;;
    type) test "$2" = - && test "$(cat)" = "$TILO_PASS" ;;
    greeter-ready) grep -q 'Password' "$run/display" ;;
    keys) test "$2" = ret && echo 'Cycle User  Password' > "$run/display" ;;
    login)
      test "$#" = 2 && test "$2" = --passcode-only || exit 92
      grep -q 'Password' "$run/display" || exit 93
      printf 'Back up your\nTilo identity' > "$run/display" ;;
  esac
}
echo 'Unlock Tilo' > "$run/display"
''' + resume
        with tempfile.TemporaryDirectory() as temporary:
            result = subprocess.run(['bash', '-c', script, 'test', str(library), temporary],
                                    capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((Path(temporary) / '10-oobe-backup-resumed.png').exists())
            self.assertNotIn('dummy-secret', result.stderr + result.stdout)

    def test_screen_observation_rejects_capture_ocr_and_artifact_failures(self):
        library = Path(__file__).resolve().parents[1] / 'dev/installer-cycle-lib.sh'
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            for failure in ('shot', 'ocr', 'copy'):
                with self.subTest(failure=failure):
                    script = r'''
set -euo pipefail
source "$1"
run="$2"; out="$2"; vm=fixture
fixture() {
  if [ "$1" = shot ]; then
    [ "$failure" != shot ] || return 7
    printf 'frame' > "$run/$2.png"
  else
    printf 'stopped\n'
  fi
}
tesseract() { printf 'ready\n'; [ "$failure" != ocr ]; }
cp() { [ "$failure" != copy ] && command cp "$@"; }
failure="$3"
name=observe
printf 'old frame' > "$run/observe.png"
if wait_screen result ready 1 0; then exit 91; fi
'''
                    result = subprocess.run(['bash', '-c', script, 'test', str(library), str(base), failure],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_shell_failure_stops_before_typing_even_when_terminal_is_visible(self):
        library = Path(__file__).resolve().parents[1] / 'dev/installer-cycle-lib.sh'
        check = SCRIPT[SCRIPT.index('check_hostname()'):SCRIPT.index('check_hostname 16-desktop-config')]
        script = r'''
set -euo pipefail
source "$1"
run="$2"; out="$2"; vm=fixture; frame="$3"
fixture() {
  echo "$*" >> "$out/events"
  if [ "$1" = shot ]; then printf 'frame' > "$run/$2.png"; fi
}
tesseract() { printf '%s\n' "$frame"; }
session_failure() { echo "failure $1" >> "$out/events"; }
die() { exit 42; }
''' + check + 'check_hostname desktop\n'
        for message in ("The shell couldn't start", "The shell couldn’t\nstart"):
            with self.subTest(message=message), tempfile.TemporaryDirectory() as temporary:
                frame = f"Terminal\n{message}\ndevices has no action openTerminal"
                result = subprocess.run(['bash', '-c', script, 'test', str(library), temporary, frame],
                                        capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode, 42, result.stderr)
                self.assertEqual((Path(temporary) / 'events').read_text().splitlines(),
                                 ['keys ctrl-alt-t', 'shot observe', 'failure desktop-terminal-problem'])
                evidence = Path(temporary) / 'desktop-terminal-view-error'
                self.assertEqual(evidence.with_suffix('.txt').read_text(), frame)
                self.assertEqual(evidence.with_suffix('.png').read_text(), 'frame')

    def test_graphics_selection_and_encoder_pin(self):
        with self.subTest(phase="selected_graphics_reaches_every_boot_with_either_tpm_mode"):
            parser = SCRIPT[SCRIPT.index('medium="${1:?'):SCRIPT.index('[ -f "$medium" ]')]
            # The medium's trust decides whether the installer's preflight needs
            # the proof argument on its own: a development-unsigned medium does,
            # while a release medium needs it only for the separately signed
            # target the caller pins. The fixture medium does not exist, so this
            # read is the release case.
            medium_trust = SCRIPT[SCRIPT.index('medium_trust="$(python3'):SCRIPT.index('proof_arg=()')]
            proof_selection = SCRIPT[SCRIPT.index('proof_arg=()'):SCRIPT.index('if [ "$software_tpm" -eq 1 ]; then', SCRIPT.index('proof_arg=()'))]
            # Every boot passes the selected graphics flag. A boot may name
            # more after its TPM mode (the one that serves its serial line as a
            # socket, for instance), so the tail is captured rather than
            # assumed to end at the proof argument.
            pattern = re.compile(
                r'if \[ "\$software_tpm" -eq 1 \]; then\n'
                r'  "\$vm" (boot-(?:installer|target)) "\$display_arg" --tpm( [^\n]*)?\n'
                r'else\n'
                r'  "\$vm" \1 "\$display_arg" --no-tpm( [^\n]*)?\n'
                r'fi')
            matches = list(pattern.finditer(SCRIPT))
            self.assertEqual([match.group(1) for match in matches],
                             ['boot-installer', 'boot-target', 'boot-target', 'boot-target'])
            # Only the installer carries the proof. Every installed boot
            # needs the serial socket for failure diagnostics.
            self.assertEqual(
                [((match.group(2) or '').strip(), (match.group(3) or '').strip()) for match in matches],
                [('"${proof_arg[@]}"', '"${proof_arg[@]}"'),
                 *[('--serial-socket', '--serial-socket')] * 3])
            blocks = [match.group(0) for match in matches]
            script = ('set -euo pipefail\n' + parser + '\n' + medium_trust + '\n' + proof_selection
                      + '\nvm=fixture\nfixture() { printf "%s|%s|%s|%s\\n" "$1" "$2" "$3" "${4:-}"; }\n'
                      + '\n'.join(blocks))
            for graphics, flag in (('gl', '--gl'), ('software', '--2d')):
                for tpm in (False, True):
                    for signed in (False, True):
                        args = ['bash', '-c', script, 'cycle', '/fixture/medium', '--graphics', graphics]
                        if tpm:
                            args.append('--software-tpm')
                        env = dict(os.environ)
                        env.pop('TILO_EXPECTED_INSTALLED_REF', None)
                        if signed:
                            args.append('--guided-alongside')
                            env['TILO_EXPECTED_INSTALLED_REF'] = 'registry.tilo.so/tilo/tilo@sha256:' + 'a' * 64
                        result = subprocess.run(args, text=True, capture_output=True, env=env)
                        self.assertEqual(result.returncode, 0, result.stderr)
                        tpm_flag = '--tpm' if tpm else '--no-tpm'
                        proof_flag = '--install-proof' if signed else ''
                        self.assertEqual(result.stdout.splitlines(),
                            [f'boot-installer|{flag}|{tpm_flag}|{proof_flag}',
                             *[f'boot-target|{flag}|{tpm_flag}|--serial-socket'] * 3])
            result = subprocess.run(['bash', '-c', script, 'cycle', '/fixture/medium', '--graphics', 'bad'],
                                    text=True, capture_output=True)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, '')
        with self.subTest(phase="prebuilt_encoder_pin_and_explicit_local_fallback"):
            start = SCRIPT.index('encoder="${TILO_PROFILE_ENCODER:-}"')
            end = SCRIPT.index('command -v tesseract', start)
            admission = SCRIPT[start:end]
            with tempfile.TemporaryDirectory() as temporary:
                encoder = Path(temporary) / 'profile-encoder'
                encoder.write_text('#!/bin/sh\nprintf "encoder:%s\\n" "$1"\n')
                encoder.chmod(0o755)
                digest = hashlib.sha256(encoder.read_bytes()).hexdigest()
                script = 'set -euo pipefail\nbuild_profile_encoder=0\ndev_dir=/fixture/os/dev\n' + admission + '\n"${encoder_command[@]}" fixture-argument\n'
                env = dict(os.environ, TILO_PROFILE_ENCODER=str(encoder), TILO_PROFILE_ENCODER_SHA256=digest)
                good = subprocess.run(['bash', '-c', script], env=env, capture_output=True, text=True)
                self.assertEqual(good.returncode, 0, good.stderr)
                self.assertEqual(good.stdout.strip(), 'encoder:fixture-argument')
                env['TILO_PROFILE_ENCODER_SHA256'] = '0' * 64
                bad = subprocess.run(['bash', '-c', script], env=env, capture_output=True, text=True)
                self.assertEqual(bad.returncode, 2)
                self.assertEqual(bad.stdout, '')
                self.assertIn('SHA256 differs', bad.stderr)
                local_script = 'set -euo pipefail\nbuild_profile_encoder=1\ndev_dir=/fixture/os/dev\n' + admission + '\nprintf "%s\\n" "${encoder_command[@]}"\n'
                clean = dict(os.environ)
                clean.pop('TILO_PROFILE_ENCODER', None)
                clean.pop('TILO_PROFILE_ENCODER_SHA256', None)
                local = subprocess.run(['bash', '-c', local_script], env=clean, capture_output=True, text=True)
                self.assertEqual(local.returncode, 0, local.stderr)
                self.assertIn('/tools/imager-profile/Cargo.toml', local.stdout)
                self.assertNotIn('--example', local.stdout)


if __name__ == '__main__':
    unittest.main()
