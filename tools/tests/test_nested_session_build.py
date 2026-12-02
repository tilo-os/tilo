"""The nested-session build: pieces kept by their own inputs, assembled without compiling here."""
import hashlib
import os
import subprocess
import tempfile
import time
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# What a fake `t` gives for each check the build asks for, laid out as t lays a check's outputs
# out: under the path the check's `outputs` names.
FAKE_T = r"""#!/bin/bash
printf '%s\n' "$*" >> "$T_CALLS"
written=()
w() { mkdir -p "$(dirname "$1")"; printf '%s\n' "$2" > "$1"; written+=("$1"); }
# The build asks for t's listing as text (`--human`), whatever T_OUTPUT says.
if [[ $1 == outputs && $2 == --human && $4 == --to ]]; then
    set -- outputs "$3" --to "$5"
    to=$4
    case $2 in
        tilolang-runtime)
            d=$to/target/tilolang-runtime
            w "$d/runtime-engines" libtilo_x_engine.so
            w "$d/libtilo_x_engine.so" engine
            w "$d/tilolang-process" runtime
            w "$d/libstd-0123.so" std
            w "$d/libruntime_dylib.so" dylib ;;
        env-runtime-dev-*)
            w "$to/target/publish/env-runtime/dev/${2#env-runtime-dev-}/env-runtime.tapp" sealed ;;
        chromium-engine)
            w "$to/target/chromium-engine/chromium/tilo-chromium-host" '#!/bin/sh'
            chmod +x "$to/target/chromium-engine/chromium/tilo-chromium-host" ;;
        nested-session-fonts)
            w "$to/target/nested-session-fonts/Inter.ttf" font ;;
        session-*)
            # A piece's programs, under the names the session runs them by.
            case ${2#session-} in
                host) programs="tilo-session tilo-launcher tilo nested-session-bus" ;;
                examples) programs="mail-stand-in" ;;
                *) programs="${2#session-}-program" ;;
            esac
            for program in $programs; do
                w "$to/target/session-pieces/${2#session-}/$program" "from $2"
            done ;;
        *) exit 9 ;;
    esac
    # What t lists of this check's outputs: the files it holds there for this tree, and none an
    # earlier fetch left beside them; one it had already is "(unchanged)". Progress to stderr.
    echo "built $2" >&2
    # A test may hold the answer, as a check that still builds does: it says it started and waits
    # to be let go.
    if [[ -n ${T_HOLD:-} ]]; then
        touch "$T_HOLD.started"
        while [[ ! -e $T_HOLD.release ]]; do sleep 0.1; done
    fi
    printf '%s\n' "${written[0]} (unchanged)" "${written[@]:1}"
    exit 0
fi
# A `t cargo build` runs in the session's own build on t and lands each program in the checkout's
# ./target, under its profile, as t does.
if [[ $1 == cargo && $2 == build ]]; then
    shift 2
    profile=debug
    words=("$@")
    for ((i = 0; i < ${#words[@]}; i++)); do
        [[ ${words[i]} != --profile ]] || profile=${words[i+1]}
    done
    d=$PWD/target/$profile; mkdir -p "$d"
    while (($#)); do
        [[ $1 != --bin ]] || { printf 'from t cargo\n' > "$d/$2"; shift; }
        shift
    done
    exit 0
fi
exit 9
"""

# The cargo a piece's job runs: it leaves each program where cargo leaves it.
FAKE_CARGO = r"""#!/bin/bash
printf '%s\n' "$*" >> "$T_CALLS"
[[ $1 == build ]] || exit 9
shift
profile=debug
words=("$@")
for ((i = 0; i < ${#words[@]}; i++)); do
    [[ ${words[i]} != --profile ]] || profile=${words[i+1]}
done
d=$CARGO_TARGET_DIR/$profile; mkdir -p "$d/examples"
while (($#)); do
    case $1 in
        --bin) printf 'built\n' > "$d/$2"; chmod +x "$d/$2"; shift ;;
        --example) printf 'built\n' > "$d/examples/$2"; shift ;;
    esac
    shift
done
"""

# `readelf -dW` of the runtime library: the libstd it links, which the assembly takes from the
# thin build beside it.
FAKE_READELF = "#!/bin/sh\necho ' 0x1 (NEEDED) Shared library: [libstd-0123.so]'\n"

# The tools a person's build runs with, linked from this machine's so that no cargo and no rustc
# is there and a build here would fail.
PERSONAL_BUILD_TOOLS = (
    "bash", "find", "mkdir", "rm", "mv", "dirname", "realpath", "uname", "cat", "mktemp", "cp",
    "cut", "git", "grep", "nproc", "sed", "tr", "xargs", "sha256sum", "sort", "python3", "chmod",
    "head", "jq", "awk", "ln", "flock", "touch", "readlink", "sleep",
)


def link_tools(bin_dir: Path) -> None:
    """Link [`PERSONAL_BUILD_TOOLS`] into `bin_dir` from this machine's."""
    for tool in PERSONAL_BUILD_TOOLS:
        found = subprocess.run(["bash", "-c", f"command -v {tool}"], capture_output=True,
                               text=True, check=True).stdout.strip()
        (bin_dir / tool).symlink_to(found)


def parts_key() -> str:
    """The key `dist/dev/nested-session-build.sh` keeps fetched parts under: the checkout's HEAD,
    or its path where it has no git (a t job's copy of the tree)."""
    head = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--verify", "--quiet", "HEAD"],
                          capture_output=True, text=True)
    if head.returncode == 0 and head.stdout.strip():
        return head.stdout.strip()
    return "tree-" + hashlib.sha256(str(ROOT).encode()).hexdigest()[:16]


def selection(words: list[str]) -> tuple[frozenset, frozenset, frozenset, str]:
    """What a cargo build selects: its packages, its targets, its features and its profile."""
    packages, targets, features = set(), set(), set()
    profile = "dev"
    pairs = iter(words)
    for word in pairs:
        if word == "--profile":
            profile = next(pairs)
        elif word == "-p":
            packages.add(next(pairs))
        elif word in ("--bin", "--example"):
            targets.add((word, next(pairs)))
        elif word == "--features":
            features.update(next(pairs).split(","))
    return frozenset(packages), frozenset(targets), frozenset(features), profile


class NestedSessionBuildTests(unittest.TestCase):
    def test_each_piece_check_names_the_build_its_script_runs(self):
        # t starts a piece's job on a kept build of the units its `cargo` names, and main warms
        # those: a script that ran another build would compile its units afresh on every commit,
        # and a checkout made from main would find none of its own builds kept. Asked in a t job,
        # whose compiles go through t's wrapper, as in a person's checkout.
        environment = dict(os.environ, RUSTC_WRAPPER="/run/t/wrapper")
        for name in ("TILO_ENV_RUNTIME", "TILO_ENV_RUNTIME_TREES"):
            environment.pop(name, None)
        printed = subprocess.run(
            ["bash", "dist/dev/nested-session-build.sh", "--builds"],
            cwd=ROOT, env=environment, capture_output=True, text=True, check=True,
        ).stdout.splitlines()
        builds = {selection(line.split()) for line in printed}
        project = tomllib.loads((ROOT / "t.toml").read_text())
        checks = {check["name"]: check for check in project["check"]}
        named = set()
        for piece in ("host", "tilolang", "cli", "audio", "examples"):
            check = checks[f"session-{piece}"]
            self.assertTrue(any(t.startswith("idle") for t in check["on"]), check["on"])
            self.assertIn(f"--piece {piece} ", check["run"])
            self.assertIn(f"session-{piece}", checks["nested-session"]["needs"])
            words = check["cargo"].split()
            self.assertEqual(words[:2], ["build", "--locked"])
            named.add(selection(words[2:]))
        self.assertEqual(len(builds), 5, printed)
        self.assertEqual(named, builds)
        # The session is timed by the walks that drive it: its programs are optimised.
        self.assertEqual({build[3] for build in builds}, {"lounge-local"})

    def test_every_check_reading_the_session_build_says_t_handed_it_over(self):
        # A t job's build records no tree: the check's key says which tree made it
        # (dist/dev/nested-session-build.sh). A check that reads that build must say it was
        # handed by a need, or the session start refuses it as another tree's build.
        project = tomllib.loads((ROOT / "t.toml").read_text())
        reading = [check for check in project["check"]
                   if "TILO_NESTED_SESSION_BUILD" in check.get("env", {})]
        self.assertTrue(reading)
        for check in reading:
            self.assertEqual(check["env"].get("TILO_NESTED_SESSION_ON_T"), "1", check["name"])

    def test_a_job_given_the_pieces_assembles_them_and_compiles_nothing(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            bin_dir = work / "bin"
            bin_dir.mkdir()
            (bin_dir / "readelf").write_text(FAKE_READELF)
            (bin_dir / "readelf").chmod(0o755)
            # A compiler that fails: the job builds nothing of its own.
            for compiler in ("cargo", "rustc"):
                (bin_dir / compiler).write_text("#!/bin/sh\nexit 1\n")
                (bin_dir / compiler).chmod(0o755)
            pieces = work / "session-pieces"
            for piece, programs in (("host", ["tilo-session", "tilo-app-package",
                                              "nested-session-bus"]),
                                    ("tilolang", ["tilolang-process"]), ("cli", ["tilolang"]),
                                    ("audio", ["tilo-audio"]), ("examples", ["mail-stand-in"])):
                (pieces / piece).mkdir(parents=True)
                for program in programs:
                    (pieces / piece / program).write_text(f"#!/bin/sh\n# {piece}\n")
                    (pieces / piece / program).chmod(0o755)
            thin = work / "thin"
            thin.mkdir()
            for name, text in (("runtime-engines", "libtilo_x_engine.so\n"),
                               ("libtilo_x_engine.so", "engine\n"), ("tilolang-process", "rt\n"),
                               ("libstd-0123.so", "std\n"), ("libruntime_dylib.so", "dylib\n")):
                (thin / name).write_text(text)
            given = {"env-runtime": "env-runtime.tapp", "chromium/chromium": "tilo-chromium-host",
                     "fonts": "Inter.ttf"}
            for directory_name, file_name in given.items():
                (work / directory_name).mkdir(parents=True)
                (work / directory_name / file_name).write_text("given\n")
                (work / directory_name / file_name).chmod(0o755)
            environment = dict(os.environ)
            environment.update({
                "PATH": f"{bin_dir}:{environment['PATH']}", "T_RUN_ID": "a-run",
                "TILO_NESTED_APPS": "files", "TILO_NESTED_PIECES": str(pieces),
                "CARGO_TARGET_DIR": str(work / "target"), "TILO_TILOLANG_RUNTIME": str(thin),
                "TILO_ENV_RUNTIME": str(work / "env-runtime"),
                "TILO_CHROMIUM_ENGINE": str(work / "chromium"),
                "TILO_NESTED_FONTS": str(work / "fonts"),
            })
            out = work / "session"
            result = subprocess.run(
                ["bash", "dist/dev/nested-session-build.sh", str(out)],
                cwd=ROOT, env=environment, capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((out / "bin" / "tilo-session").read_text(), "#!/bin/sh\n# host\n")
            self.assertEqual((out / "bin" / "tilolang").read_text(), "#!/bin/sh\n# cli\n")
            self.assertEqual((out / "bin" / "mail-stand-in").read_text(), "#!/bin/sh\n# examples\n")
            self.assertEqual((out / "thin-app" / "libstd-0123.so").read_text(), "std\n")
            # A tilolang app installs no program of its own: the runtime it runs on is all the
            # session takes from the runtime's build.
            self.assertFalse((out / "thin-app" / "files").exists())
            self.assertTrue((out / "env-runtime" / "env-runtime.tapp").is_file())
            # A t job records no tree: its key says which tree made it.
            self.assertFalse((out / ".tilo-build-provenance").exists())

    def test_a_piece_copies_its_programs_out_under_the_names_the_session_runs(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            bin_dir = work / "bin"
            bin_dir.mkdir()
            calls = work / "calls"
            (bin_dir / "cargo").write_text(FAKE_CARGO)
            (bin_dir / "cargo").chmod(0o755)
            environment = dict(os.environ)
            environment.update({"PATH": f"{bin_dir}:{environment['PATH']}", "T_RUN_ID": "a-run",
                                "T_CALLS": str(calls), "CARGO_TARGET_DIR": str(work / "target")})
            to = work / "piece"
            result = subprocess.run(
                ["bash", "dist/dev/nested-session-build.sh", "--piece", "examples", str(to)],
                cwd=ROOT, env=environment, capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(sorted(p.name for p in to.iterdir()),
                             ["fake-power", "icloud-double", "mail-stand-in", "speed-double"])
            ran = calls.read_text().split()
            self.assertEqual(ran[:4], ["build", "--locked", "--profile", "lounge-local"])


    def test_a_t_job_without_an_env_runtime_names_the_check_that_seals_it(self):
        # A t job never fetches what its needs did not hand it, and the script never resolves a
        # registry image by name, which no check's egress pins.
        environment = dict(os.environ)
        for name in ("TILO_ENV_RUNTIME", "TILO_ENV_RUNTIME_TREES"):
            environment.pop(name, None)
        environment["T_RUN_ID"] = "a-run"
        environment["TILO_NESTED_APPS"] = ""
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            bin_dir = work / "bin"
            bin_dir.mkdir()
            # No compiler: the host build fails at once, and the env-runtime's refusal is what
            # the run says about it.
            (bin_dir / "cargo").write_text("#!/bin/sh\nexit 1\n")
            (bin_dir / "cargo").chmod(0o755)
            environment["PATH"] = f"{bin_dir}:{environment['PATH']}"
            environment["CARGO_TARGET_DIR"] = str(work / "target")
            environment["TILO_CHROMIUM_ENGINE"] = str(work / "none")
            environment["TILO_NESTED_FONTS"] = str(work / "none")
            environment["TILO_TILOLANG_RUNTIME"] = str(work / "none")
            result = subprocess.run(
                ["bash", "dist/dev/nested-session-build.sh", str(work / "out")],
                cwd=ROOT, env=environment, capture_output=True, text=True, check=False,
            )
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("the env-runtime comes from the env-runtime-dev check", result.stderr)

    def test_a_person_s_build_comes_from_t_piece_by_piece_and_compiles_nothing_here(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            bin_dir = work / "bin"
            bin_dir.mkdir()
            (bin_dir / "t").write_text(FAKE_T)
            (bin_dir / "t").chmod(0o755)
            (bin_dir / "readelf").write_text(FAKE_READELF)
            (bin_dir / "readelf").chmod(0o755)
            link_tools(bin_dir)
            calls = work / "calls"
            key = parts_key()
            # A font an earlier build of this checkout left in the copy kept for its key.
            stale = (work / ".cache/tilo/session-parts" / key / "nested-session-fonts"
                     / "target/nested-session-fonts")
            stale.mkdir(parents=True)
            (stale / "Old.ttf").write_text("old\n")
            environment = {"PATH": str(bin_dir), "HOME": directory, "T_CALLS": str(calls),
                           "CARGO_TARGET_DIR": str(work / "target"), "TILO_NESTED_APPS": ""}
            out = work / "session"
            result = subprocess.run(
                ["bash", "dist/dev/nested-session-build.sh", str(out)],
                cwd=ROOT, env=environment, capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            asked = calls.read_text().splitlines()
            # Every piece is its own ask, so each is kept by its own inputs; nothing builds here.
            for check in ("session-host", "session-tilolang", "session-cli", "session-audio",
                          "session-examples", "tilolang-runtime",
                          f"env-runtime-dev-{os.uname().machine}", "chromium-engine",
                          "nested-session-fonts"):
                self.assertTrue(any(line.startswith(f"outputs --human {check} --to") for line in asked),
                                asked)
            self.assertFalse([line for line in asked if line.startswith("cargo")], asked)
            self.assertEqual((out / "bin" / "tilo-session").read_text(), "from session-host\n")
            self.assertEqual((out / "bin" / "tilo").read_text(), "from session-host\n")
            self.assertEqual((out / "bin" / "mail-stand-in").read_text(),
                             "from session-examples\n")
            self.assertEqual((out / "thin-app" / "libtilo_x_engine.so").read_text(), "engine\n")
            self.assertEqual((out / "thin-app" / "libstd-0123.so").read_text(), "std\n")
            self.assertTrue((out / "env-runtime" / "env-runtime.tapp").is_file())
            self.assertTrue((out / "chromium-engine" / "tilo-chromium-host").is_file())
            self.assertEqual(sorted(p.name for p in (out / "fonts").iterdir()), ["Inter.ttf"])
            self.assertTrue((out / "language-packs").is_dir())
            # What t brought is kept under this key for the next checkout of it, and the
            # checkout's copy holds exactly the files t listed, never a past build's.
            copy = work / ".cache/tilo/session-parts" / key / "session-host"
            self.assertEqual((copy / "target/session-pieces/host/tilo-session").read_text(),
                             "from session-host\n")
            self.assertTrue((stale / "Old.ttf").is_file())
            # t's job records no tree, so taking its build records it here: the run that reuses
            # it is this checkout's.
            self.assertTrue((out / ".tilo-build-provenance").exists())
            self.assertTrue((out / "thin-app" / ".tilo-build-provenance").exists())

            # One program again, as `cargo headless swap` asks: that program alone, built by t in
            # the session's own build there, which lands it in the checkout's target directory;
            # moved in place from there. A program the checkout had built is put back after.
            landed = ROOT / "target" / "lounge-local" / "tilo-launcher"
            kept = landed.read_bytes() if landed.is_file() else None
            asked_before = len(calls.read_text().splitlines())
            try:
                result = subprocess.run(
                    ["bash", "dist/dev/nested-session-build.sh", "--program", "tilo-launcher",
                     str(out)],
                    cwd=ROOT, env=environment, capture_output=True, text=True, check=False,
                )
            finally:
                if kept is None:
                    landed.unlink(missing_ok=True)
                else:
                    landed.write_bytes(kept)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual((out / "bin" / "tilo-launcher").read_text(), "from t cargo\n")
            swap = calls.read_text().splitlines()[asked_before:]
            self.assertEqual([line for line in swap if line.startswith("outputs")], [], swap)
            (build,) = [line for line in swap if line.startswith("cargo build")]
            self.assertIn("--bin tilo-launcher", build)
            self.assertEqual(build.count("--bin"), 1, build)
            refused = subprocess.run(
                ["bash", "dist/dev/nested-session-build.sh", "--program", "notes", str(out)],
                cwd=ROOT, env=environment, capture_output=True, text=True, check=False,
            )
            self.assertEqual(refused.returncode, 1)
            self.assertIn("notes is no program of the session's build", refused.stderr)

    def test_a_checkout_waits_for_no_other_checkouts_fetch(self):
        # The account's one fetch lock, held while t built a check another checkout had asked
        # for, stopped every session on the machine for as long as that build took. Each
        # checkout now holds its own lock, and only once t has answered, so a fetch still
        # building in one never holds up another's.
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            bin_dir = work / "bin"
            bin_dir.mkdir()
            (bin_dir / "t").write_text(FAKE_T)
            (bin_dir / "t").chmod(0o755)
            (bin_dir / "readelf").write_text(FAKE_READELF)
            (bin_dir / "readelf").chmod(0o755)
            link_tools(bin_dir)
            hold = work / "hold"

            def environment(name: str, held: bool) -> dict:
                target = work / name / "target"
                target.mkdir(parents=True)
                env = {"PATH": str(bin_dir), "HOME": directory, "CARGO_TARGET_DIR": str(target),
                       "T_CALLS": str(work / f"{name}.calls"), "TILO_NESTED_APPS": ""}
                if held:
                    env["T_HOLD"] = str(hold)
                return env

            slow = subprocess.Popen(
                ["bash", "dist/dev/nested-session-build.sh", str(work / "slow" / "session")],
                cwd=ROOT, env=environment("slow", True),
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
            try:
                deadline = time.monotonic() + 60
                while not hold.with_name("hold.started").exists():
                    self.assertLess(time.monotonic(), deadline, "the slow fetch never started")
                    self.assertIsNone(slow.poll(), "the slow build ended before it was held")
                    time.sleep(0.05)
                fast = subprocess.run(
                    ["bash", "dist/dev/nested-session-build.sh", str(work / "fast" / "session")],
                    cwd=ROOT, env=environment("fast", False),
                    capture_output=True, text=True, timeout=60, check=False,
                )
                self.assertEqual(fast.returncode, 0, fast.stdout + fast.stderr)
                self.assertIsNone(slow.poll(), "the slow fetch ended before it was let go")
            finally:
                hold.with_name("hold.release").touch()
                stdout, stderr = slow.communicate(timeout=60)
            self.assertEqual(slow.returncode, 0, stdout + stderr)


if __name__ == "__main__":
    unittest.main()
