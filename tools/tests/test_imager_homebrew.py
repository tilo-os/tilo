"""Exercise the publisher against a disposable tap, with no GitHub credentials."""

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]


def git(repo, *args):
    return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()


class TapRelease(unittest.TestCase):
    def test_audit_before_push(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            remote = work / "tilo-os/homebrew-tilo.git"
            remote.mkdir(parents=True)
            git(remote, "init", "--bare", "-b", "main")
            seed = work / "seed"
            git(work, "clone", "-q", remote, seed)
            (seed / "Formula").mkdir()
            (seed / "Formula/tilo-imager.rb").write_text('version "0.1.0"\n')
            git(seed, "add", ".")
            git(seed, "-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "-m", "old")
            git(seed, "push", "-q", "origin", "main")
            original = git(remote, "rev-parse", "HEAD")
            assets = work / "assets"
            assets.mkdir()
            for os_name, suffix in (("linux", "tar.gz"), ("macos", "dmg")):
                for arch in ("x86_64", "aarch64"):
                    path = assets / f"tilo-imager-{os_name}-{arch}.{suffix}"
                    path.write_bytes(path.name.encode())

            def command(name, script):
                path = work / name
                path.write_text("#!/bin/bash\nset -eu\n" + script)
                path.chmod(0o700)

            command("curl", """if [[ "$*" != *installation/repositories* ]]; then exec /usr/bin/curl "$@"; fi
echo '{"total_count":1,"repositories":[{"full_name":"tilo-os/homebrew-tilo"}]}'""")
            env = dict(os.environ, PATH=f"{work}:{os.environ['PATH']}", TILO_RELEASE_SERVER="https://example.invalid",
                       GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0=f"url.{remote}.insteadOf",
                       GIT_CONFIG_VALUE_0="https://example.invalid/tilo-os/homebrew-tilo.git",
                       GITHUB_REF_NAME="imager-v0.2.0", HOMEBREW_TAP_TOKEN="fixture",
                       TILO_IMAGER_MACOS_ENABLED="1", FIXTURE=temp)

            def publish(**extra):
                return subprocess.run(["bash", "apps/imager/packaging/publish-homebrew-tap.sh", assets],
                                      cwd=ROOT, env={**env, **extra}, capture_output=True, text=True)

            real = os.environ.get("TILO_TEST_REAL_BREW") == "1"
            if not real:
                command("brew", """
test -z "${HOMEBREW_TAP_TOKEN:-}"
repo=$FIXTURE/audit
case "$1" in
  tap) git clone -q "$3" "$repo" ;;
  --repository) echo "$repo" ;;
  trust) ;;
  audit)
    git -C "$repo" rev-parse HEAD >>"$FIXTURE/revisions"
    if [[ "$*" == *--cask* && -n ${REJECT:-} ]]; then exit 1; fi ;;
  untap) rm -rf "$repo" ;;
  *) exit 2 ;;
esac
""")
                self.assertNotEqual(publish(REJECT="1").returncode, 0)
                self.assertEqual(git(remote, "rev-parse", "HEAD"), original)
            result = publish()
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            published = git(remote, "rev-parse", "HEAD")
            self.assertNotEqual(published, original)
            if not real:
                revisions = (work / "revisions").read_text().splitlines()
                self.assertEqual(len(revisions), 4)
                self.assertEqual(revisions[-2:], [published, published])
            for folder, platform in (("Formula", "linux"), ("Casks", "macos")):
                content = git(remote, "show", f"HEAD:{folder}/tilo-imager.rb")
                self.assertIn('version "0.2.0"', content)
                for asset in assets.glob(f"*-{platform}-*"):
                    self.assertIn(hashlib.sha256(asset.read_bytes()).hexdigest(), content)
