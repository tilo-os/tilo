#!/usr/bin/env python3
"""Keep the toolkit's host inputs explicit.

locale and diagnostics from the process that runs them
(`ui::process::ProcessEnvironment`, `ComponentRunnerInputs`). Only the native
runner reads them from the process, so the same toolkit works where there
is no process environment to read.

This check fails on a process-environment read (`env::var`, `env::var_os`,
`env::vars`, `env::args`) in `crates/ui/ui-core/src`,
`crates/sdk/tilo-process-services/src`, the collab client below the toolkit
(`crates/core/collaboration/src`) and the process inputs themselves
(`crates/platform/tilo-process/src/environment`) outside:

* the native modules (`src/native/`);
* test code (`*tests.rs` files and each file's trailing test module);
* the files in ``NATIVE_RUNNER_FILES`` below, which are the native runner and
  its capture tools, and the files in ``PENDING`` which still read the
  process directly.

``PENDING`` may only shrink: an entry that no longer reads the environment is
reported so it is removed.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from crate_paths import crate  # noqa: E402
from judged import add_staged_argument, judged  # noqa: E402
from rust_source import blank_test_items  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
# The toolkit's sources, and the code below it that reads host inputs as the
# toolkit does: each root with the files of it that are checked (all, or one
# module and its children).
SRCS = (
    crate("tilo-ui-base") / "src",
    crate("tilo-ui-app") / "src",
    crate("tilo-ui") / "src",
    crate("tilo-ui-render") / "src",
    crate("tilo-ui-assistant") / "src",
    crate("tilo-ui-charts") / "src",
    crate("tilo-ui-choosers") / "src",
    crate("tilo-ui-drawing") / "src",
    crate("tilo-ui-input-widgets") / "src",
    crate("tilo-ui-media-widgets") / "src",
    crate("tilo-ui-window-widgets") / "src",
    crate("tilo-ui-webview") / "src",
    crate("tilo-ui-conversation") / "src",
    crate("tilo-ui-keypad") / "src",
    crate("tilo-ui-timeline") / "src",
    crate("tilo-ui-capture") / "src",
    crate("tilo-ui-video") / "src",
    crate("tilo-ui-secret") / "src",
    crate("tilo-ui-search") / "src",
    crate("tilo-ui-file-picker") / "src",
    crate("tilo-ui-nav") / "src",
    crate("tilo-ui-map") / "src",
    crate("tilo-ui-model") / "src",
    crate("tilo-ui-controls") / "src",
    crate("tilo-ui-chrome") / "src",
    crate("tilo-ui-math") / "src",
)
BELOW_TOOLKIT = (
    (crate("tilo-process-services") / "src", None),
    (crate("tilo-collaboration") / "src", None),
    (crate("tilo-process") / "src", "environment"),
)

NATIVE_PREFIXES = ("native/",)

# The native runner and the tools that drive it.
NATIVE_RUNNER_FILES = {
    "app/native_runner.rs",
    "app/native_runner/startup.rs",
    "application/runner.rs",
    "dx12_shader_cache.rs",
    "launch.rs",
    "native_scenario.rs",
    "offscreen.rs",
    "presentation_feedback.rs",
    "profiling/resource_trace.rs",
    "render_thread.rs",
    "render_thread/remote.rs",
    "surface_services.rs",
    "window_icon.rs",
}

# Portable code that still reads the process directly.
PENDING: set[str] = set()

ENV_READ = re.compile(r"\benv::(?:var|var_os|vars|vars_os|args|args_os)\b")
COMMENT = re.compile(r"(?m)//.*$")


def production_source(text: str) -> str:
    """Drop comments and every item or block depending on `cfg(test)`."""
    return blank_test_items(COMMENT.sub(lambda m: " " * len(m.group()), text))


def is_exempt(relative: str) -> bool:
    return (
        relative.startswith(NATIVE_PREFIXES)
        or relative.endswith("tests.rs")
        or "/tests/" in relative
        or relative in NATIVE_RUNNER_FILES
    )


def host_audit(files) -> list[str]:
    """Host services, the collab client and the host inputs read the process
    only in their native backends (`native/`, `<module>/native.rs`)."""
    violations: list[str] = []
    for scope, module in BELOW_TOOLKIT:
        for relative, source in files.sources(scope):
            within = relative.relative_to(scope).as_posix()
            if module is not None and within != f"{module}.rs" and not within.startswith(f"{module}/"):
                continue
            if (
                within.startswith(NATIVE_PREFIXES)
                or within.endswith("/native.rs")
                or within.endswith("tests.rs")
            ):
                continue
            text = production_source(source)
            for hit in ENV_READ.finditer(text):
                line = text.count("\n", 0, hit.start()) + 1
                violations.append(
                    f"{scope.as_posix()}/{within}:{line}: reads the process "
                    "environment outside the native backends"
                )
    return violations


def audit(root: Path = ROOT, staged: bool = False) -> list[str]:
    files = judged(root, staged)
    violations: list[str] = host_audit(files)
    readers: set[str] = set()

    def hits(within: str, text: str) -> list:
        if is_exempt(within):
            return []
        return list(ENV_READ.finditer(production_source(text)))

    def scope_of(within: str) -> Path:
        return next((scope for scope in SRCS if (root / scope / within).is_file()), SRCS[-1])

    for scope in SRCS:
        for relative, text in files.sources(scope):
            within = relative.relative_to(scope).as_posix()
            if is_exempt(within):
                continue
            code = production_source(text)
            reads = list(ENV_READ.finditer(code))
            if not reads:
                continue
            readers.add(within)
            if within in PENDING:
                continue
            for hit in reads:
                line = code.count("\n", 0, hit.start()) + 1
                violations.append(
                    f"{scope.as_posix()}/{within}:{line}: reads the process environment; "
                    "take the value from ui::process::ProcessEnvironment or the runner inputs"
                )
    # `PENDING` may only shrink, which a file the commit stages says nothing
    # about: each entry is read whether or not the commit touched it.
    for within in sorted(PENDING - readers):
        path = scope_of(within) / within
        if not (root / path).is_file() or hits(within, files.read(path)):
            violations.append(
                f"{path.as_posix()}: no longer reads the process environment; "
                "remove it from PENDING in tools/policy/check_app_window_inputs_contract.py"
            )
    for within in sorted(NATIVE_RUNNER_FILES):
        if not any((root / scope / within).is_file() for scope in SRCS):
            violations.append(
                f"{SRCS[-1].as_posix()}/{within}: listed as a native runner file but missing"
            )
    return violations


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    add_staged_argument(parser)
    violations = audit(staged=parser.parse_args(argv).staged)
    if violations:
        print("app window-inputs contract FAILED", file=sys.stderr)
        for violation in violations:
            print(violation)
        return 1
    print("app window-inputs contract OK (portable toolkit code reads no process environment)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
